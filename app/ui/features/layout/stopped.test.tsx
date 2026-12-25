import { act } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { App } from '../../app/app';
import { AppProvider } from '../../app/context';
import { done, fakeBackend, oid } from '../../app/fake-backend';
import { Shell } from '../../app/Shell';
import type { Losses, Stopped } from '../../app/types';
import { uiState } from '../../app/ui-state';
import { mount } from '../../mount';
import { $, click, createHost, settle, type } from '../../test-utils';
import { Avatars } from '../graph/avatars';
import { TerminalSessions } from '../terminal/sessions';

// The same tests as in app/native/tests/stopped.rs, where Git itself answers.

vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
HTMLCanvasElement.prototype.getContext = (() => new Proxy({}, { get: () => () => ({}), set: () => true })) as never;
Element.prototype.scrollIntoView = () => {};

const PATH = '/src/alpha';
const PREPARED = "Merge branch 'other'";
let host: ReturnType<typeof createHost>;
let fake: ReturnType<typeof fakeBackend>;
let app: App;

const conflict = { xy: 'UU', path: 'a.txt', worktree: 'x', binary: false, has_markers: true, has_base: true, has_ours: true, has_theirs: true };
const waits = (kind: Stopped['kind'], more: Partial<Stopped> = {}): Stopped =>
  ({ kind, oid: oid(7), ours: { branch: 'main', oid: null, subject: null }, theirs: { branch: 'other', oid: null, subject: null }, message: PREPARED, ...more });
/** Shows a repository in which this waits, with these files in conflict and staged. */
async function look(stopped: Stopped | null, conflicts = 0, staged = 0) {
  fake.parts.stopped = () => stopped;
  fake.state.conflicts = conflicts ? [conflict] : [];
  fake.state.entries = [
    ...conflicts ? [{ Conflicted: { path: 'a.txt', xy: 'UU' } }] : [],
    ...Array.from({ length: staged }, (_, at) => ({ Modified: { path: `b${at}.txt`, xy: 'M.' } })),
  ];
  await act(() => app.workspace.refresh(PATH));
  await settle();
}
const banner = () => $('#operation-banner');
const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>('#operation-banner button')].find(node => node.textContent === name);
const summary = () => $<HTMLInputElement>('#commit-summary');
const commit = () => $<HTMLButtonElement>('#btn-commit');
const dialog = () => document.querySelector<HTMLElement>('[role="alertdialog"], [role="dialog"]');
const answer = async (name: string) => {
  await click([...dialog()!.querySelectorAll('button')].find(node => node.textContent === name)!);
  await settle();
};
/** Once Git has made the commit, nothing waits any more. */
const over = () => { fake.parts.stopped = () => null; fake.state.entries = []; };

beforeEach(async () => {
  localStorage.clear();
  host = createHost();
  fake = fakeBackend();
  await uiState.load(fake.backend);
  app = new App(fake.backend);
  const services = { app, avatars: new Avatars(fake.backend.invoke), terminals: new TerminalSessions(fake.backend, () => app.t) };
  act(() => mount(host.host, <AppProvider services={services}><Shell/></AppProvider>));
  await act(() => app.start());
  await act(() => app.openRepo(PATH));
  await settle();
});
afterEach(async () => {
  await settle();
  host.dispose();
  expect(fake.state.unexpected).toEqual([]);
});

it('a_stopped_merge_and_revert_have_a_banner', async () => {
  for (const [kind, title] of [['merge', 'Merging other'], ['revert', 'Reverting 0000000'], ['cherry_pick', 'Cherry-picking 0000000'], ['rebase', 'Rebasing other']] as const) {
    await look(waits(kind), 1);
    expect(banner().querySelector('strong')!.textContent).toBe(title);
    expect(button('Continue')!.disabled).toBe(true);
    await look(waits(kind), 0, 1);
    expect(button('Continue')!.disabled).toBe(false);
  }
});

it('aborting_asks_first', async () => {
  const losses: Losses = {
    files: [{ path: 'a.txt', work: 'solution' }, { path: 'big.bin', work: 'changed' }, { path: '.env', work: 'in_the_way' }],
    commits: [], not_kept: [{ path: 'big.bin', why: 'too_large' }], seen: 'these',
  };
  fake.handlers.repo_stopped_loses = () => losses;
  fake.handlers.repo_stopped_abort = () => { over(); return done; };
  for (const [kind, title] of [['merge', 'Abort the merge?'], ['revert', 'Abort the revert?'], ['cherry_pick', 'Abort the cherry-pick?'], ['rebase', 'Abort the rebase?']] as const) {
    await look(waits(kind), 1);
    const before = fake.calls('repo_stopped_abort').length;
    await click(button('Abort')!);
    await settle();
    expect(dialog()!.textContent).toContain(title);
    const said = $('.gg-modal-msg').textContent!.split('\n\n');
    expect(said.map(part => part.split(':\n')[1])).toEqual([undefined, 'a.txt', '.env', 'big.bin']);
    expect(said[1]).toContain('keeps a copy');
    expect(said[3]).toContain('lost for good');
    await answer('Cancel');
    expect(fake.calls('repo_stopped_abort')).toHaveLength(before);
    await click(button('Abort')!);
    await settle();
    await answer('Abort');
    expect(fake.calls('repo_stopped_abort').at(-1)).toEqual({ path: PATH, kind, agreed: 'these' });
    expect([banner(), summary().value]).toEqual([null, '']);
  }
});

it('what_an_abort_took_is_brought_back', async () => {
  const KEPT = 'Work that was in no commit was kept as a copy, for 30 days.';
  fake.handlers.repo_stopped_abort = () => { over(); return { ...done, kept: '20261225-abc' }; };
  fake.handlers.repo_kept_bring_back = () => ({ folder: 'D:\\back\\alpha-kept-20261225-abc', branch: 'kept-20261225-abc', renamed: [{ path: 'folder/a:b', to: 'folder/a_b' }] });
  await look(waits('merge'), 1);
  await click(button('Abort')!);
  await settle();
  await answer('Abort');
  expect($('.toast-msg').textContent).toBe(KEPT);
  // Who changes his mind has nothing done.
  await click($('#toast .toast-action'));
  await settle();
  expect(fake.calls('repo_kept_bring_back')).toEqual([]);

  fake.handlers.pick_folder = () => 'D:\\back';
  await click($('#notice-bell > button'));
  expect($('.notice.kept .notice-text').textContent).toBe(KEPT);
  await click($('.notice.kept .notice-action'));
  await settle();
  expect(fake.calls('repo_kept_bring_back')).toEqual([expect.objectContaining({ path: PATH, id: '20261225-abc', into: 'D:\\back' })]);
  expect($('.toast-msg').textContent).toBe([
    'It is back in the folder D:\\back\\alpha-kept-20261225-abc.', 'Its commits are in the new branch kept-20261225-abc.',
    'Windows cannot have these names, so they are different:\nfolder/a:b → folder/a_b',
  ].join('\n'));
});

it('a_copy_is_told_behind_the_bell_when_more_waits', async () => {
  fake.handlers.repo_stopped_skip = () => ({ code: 1, stdout: '', stderr: 'CONFLICT', kept: '20261225-abc' });
  await look(waits('cherry_pick'));
  await click(button('Skip')!);
  await settle();
  expect($('#toast.error')).not.toBeNull(); // what went wrong is told first
  expect(app.notices.store.get().items.map(item => [item.kind, item.read])).toEqual([['kept', false], ['error', true]]);
});

it('the_message_of_the_merge_is_there_but_never_over_an_own_one', async () => {
  await look(waits('merge'), 1);
  expect(summary().value).toBe(PREPARED);
  await type(summary(), 'My own');
  await look(null);
  expect(summary().value).toBe('My own');
  await look(waits('merge'), 0, 1);
  expect(summary().value).toBe('My own');
  // Going on would take the one of Git, so it says so.
  await click(button('Continue')!);
  await settle();
  expect(dialog()!.textContent).toContain('Use the message from Git?');
  await answer('Cancel');
  expect(fake.calls('repo_stopped_continue')).toEqual([]);
  await click(button('Continue')!);
  await settle();
  await answer('Continue');
  expect(fake.calls('repo_stopped_continue')).toEqual([{ path: PATH, kind: 'merge' }]);
  expect(summary().value).toBe('My own');
});

it('continue_and_commit_make_the_same_commit', async () => {
  fake.handlers.repo_stopped_continue = () => { over(); return done; };
  fake.handlers.commit = () => { over(); };
  await look(waits('merge'), 0, 2);
  await click(button('Continue')!);
  await settle();
  expect([dialog(), banner(), summary().value]).toEqual([null, null, '']);
  await look(waits('merge'), 0, 2);
  await click(commit());
  await settle();
  // Continue takes the message that Git has prepared.
  expect(fake.calls('commit')).toEqual([{ path: PATH, message: PREPARED, amend: false, signOff: false }]);
  expect([banner(), summary().value]).toEqual([null, '']);
});

it('a_merge_that_took_only_ours_can_be_committed', async () => {
  fake.handlers.commit = () => { over(); };
  await look(waits('merge'));
  fake.state.entries = [{ Untracked: { path: 'other.txt' } }];
  await act(() => app.workspace.refresh(PATH));
  expect([commit().textContent, commit().disabled]).toEqual(['Commit', false]);
  await click(commit());
  await settle();
  expect(fake.calls('commit')).toHaveLength(1);
  expect(fake.calls('stage_files')).toEqual([]); // it is no part of the merge
});

it('an_empty_pick_offers_to_skip', async () => {
  fake.handlers.repo_stopped_skip = () => { over(); return done; };
  await look(waits('cherry_pick'), 0, 1);
  expect(button('Skip')).toBeUndefined();
  await look(waits('cherry_pick'));
  expect(button('Continue')).toBeUndefined(); // Git would refuse that
  await click(button('Skip')!);
  await settle();
  expect(fake.calls('repo_stopped_skip')).toEqual([{ path: PATH, kind: 'cherry_pick', agreed: '' }]);
  expect([dialog(), banner(), summary().value]).toEqual([null, null, '']);
});

it('the_window_of_another_program_ended_it', async () => {
  await look(waits('merge'), 0, 1);
  expect(summary().value).toBe(PREPARED);
  await look(null);
  expect([banner(), summary().value]).toEqual([null, '']);
});

it('nothing_is_committed_when_something_else_waits_by_now', async () => {
  await look(waits('merge'), 0, 1);
  fake.parts.stopped = () => null;
  await click(commit());
  await settle();
  expect(fake.calls('commit')).toEqual([]);
  expect($('#toast.error').textContent).toContain('Nothing was committed');
});
