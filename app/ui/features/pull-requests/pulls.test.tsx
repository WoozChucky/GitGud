import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, deferred, fakeShell, settle, texts, type, type Handler } from '../../test-utils';
import type { Host, PullRequest } from '../../shared/hosting';
import type { Provider } from '../../shared/providers';
import { UNKNOWN_COMMITS } from '../../shared/refusals';
import { forgetUnsent } from '../../shared/unsent';
import { FocusFeed } from './FocusFeed';
import { PullsPanel, type PullsPanelProps } from './PullsPanel';

const pull = (number: number, patch: Partial<PullRequest> = {}): PullRequest => ({
  number, title: 'PR ' + number, state: 'open', author: { login: 'ann', avatar_url: null }, source_branch: 'topic', target_branch: 'main',
  draft: false, created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-02T00:00:00Z', url: 'https://x/' + number, labels: [], body: '', head_commit: 'aaa', ...patch,
});
let host: ReturnType<typeof createHost>;
let handlers: Record<string, Handler>;
let shell: ReturnType<typeof fakeShell>;
let props: PullsPanelProps;
const at = (name: string, provider: Provider = 'github'): Host => ({ profile: 'default', provider, server: null, repo: { owner: 'o', name }, login: 'x' });
const provider = (name: string | null, has_token = true) => ({ path }: { path?: string } = {}) => ({
  provider: name, repo: { owner: 'o', name: 'r' }, has_token, host: name && has_token ? at(path === '/b' ? 'b' : 'a', name as Provider) : null,
});
const render = async (patch: Partial<PullsPanelProps> = {}) => {
  props = { ...props, ...patch };
  act(() => mount(host.host, <PullsPanel {...props}/>));
  await settle();
};
const calls = (command: string) => shell.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

beforeEach(() => {
  host = createHost();
  forgetUnsent('default');
  handlers = {
    integrations_status: provider('github'),
    repo_pulls: () => [pull(1), pull(2, { draft: true, body: 'fixes `x`', author: { login: 'bob', avatar_url: null } })],
    repo_pr_comments: () => ({ comments: [], has_more: false }),
    repo_pr_reviews: () => [],
    repo_pr_stack: () => ({ parent: null, children: [] }),
  };
  shell = fakeShell(handlers);
  props = { shell, repoPath: '/a', active: true, revision: 0, poll: 0, jump: null, onCount: vi.fn() };
});
afterEach(() => host.dispose());

describe('pull request list', () => {
  it('requests nothing until its section is open', async () => {
    await render({ active: false });
    expect(shell.invoke).not.toHaveBeenCalled();
    await render({ active: true });
    expect(texts('.pulls-title')).toEqual(['PR 1', 'PR 2']);
    expect(props.onCount).toHaveBeenLastCalledWith(2);
  });
  it('searches number, title and author', async () => {
    await render();
    await type($<HTMLInputElement>('#pulls-search'), 'BOB');
    expect(texts('.pulls-num')).toEqual(['#2']);
    await type($<HTMLInputElement>('#pulls-search'), 'zzz');
    expect(texts('.empty-state-title')).toEqual(['tabs.pulls.noMatch']);
  });
  it('keeps the search and its keyboard while the list comes again', async () => {
    await render();
    const search = $<HTMLInputElement>('#pulls-search');
    search.focus();
    const list = deferred<PullRequest[]>();
    handlers.repo_pulls = () => list.promise;
    await click($('#btn-pulls-refresh'));
    await settle();
    expect(texts('.pulls-title')).toEqual([]);
    await type($<HTMLInputElement>('#pulls-search'), 'bob');
    await act(async () => list.resolve([pull(1), pull(2, { author: { login: 'bob', avatar_url: null } })]));
    await settle();
    expect([$('#pulls-search') === search, document.activeElement === search, search.value]).toEqual([true, true, 'bob']);
    expect(texts('.pulls-num')).toEqual(['#2']);
    // There is nothing to search in.
    handlers.repo_pulls = () => [];
    await click($('#btn-pulls-refresh'));
    await settle();
    expect($('#pulls-search')).toBeNull();
  });
  it('explains a missing remote, a missing token, and errors', async () => {
    handlers.integrations_status = provider(null);
    await render();
    expect(texts('.empty-state-title')).toEqual(['tabs.pulls.emptyNoOrigin']);
    handlers.integrations_status = provider('gitlab', false);
    await render({ revision: 1 });
    await click($('#btn-pulls-connect'));
    expect(shell.openSettings).toHaveBeenCalledWith('integrations');
    handlers.integrations_status = () => { throw 'offline'; };
    await render({ revision: 2 });
    expect(texts('.empty-state-hint')).toEqual(['offline']);
    handlers.integrations_status = provider('github');
    await click($('.empty-state-action'));
    expect(texts('.pulls-title')).toHaveLength(2);
  });
  it('takes in news quietly and keeps the open detail and its draft', async () => {
    await render();
    await click($('.pulls-row'));
    await settle();
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'draft');
    const news = deferred<PullRequest[]>();
    handlers.repo_pulls = () => news.promise;
    await render({ poll: 1 });
    expect(texts('.pulls-num')).toEqual(['#1', '#2']);
    await act(async () => news.resolve([pull(3), pull(1, { title: 'Renamed' })]));
    await settle();
    expect(texts('.pulls-num')).toEqual(['#3', '#1']);
    expect($('#pr-detail-head strong').textContent).toBe('Renamed');
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('draft');
    handlers.repo_pulls = () => { throw 'offline'; };
    await render({ poll: 2 });
    expect(texts('.pulls-num')).toEqual(['#3', '#1']);
  });
  it('drops a slow response for the previous filter', async () => {
    const slow = deferred<PullRequest[]>();
    handlers.repo_pulls = ({ stateFilter }) => stateFilter === 'open' ? slow.promise : [pull(9, { state: 'closed' })];
    await render();
    await click(document.querySelectorAll('.pulls-state')[2]);
    await settle();
    await act(async () => slow.resolve([pull(1)]));
    expect(texts('.pulls-num')).toEqual(['#9']);
  });
});

describe('pull request detail', () => {
  const open = async (index = 0) => { await click(document.querySelectorAll('.pulls-row')[index]); await settle(); };

  it('opens below its row and closes with another click', async () => {
    await render();
    const [first, second] = document.querySelectorAll('.pulls-row');
    await click(first);
    await settle();
    expect(first.nextElementSibling?.id).toBe('pr-detail');
    expect(first.getAttribute('aria-expanded')).toBe('true');
    await click(second);
    await settle();
    expect(second.nextElementSibling?.id).toBe('pr-detail');
    expect(document.querySelectorAll('#pr-detail')).toHaveLength(1);
    await click(second);
    expect($('#pr-detail')).toBeNull();
  });
  it('stays open, with its draft, when a search leaves it out', async () => {
    await render();
    await click($('.pulls-row'));
    await settle();
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'half a thought');
    await type($<HTMLInputElement>('#pulls-search'), 'bob');
    expect(texts('.pulls-num')).toEqual(['#1', '#2']);
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('half a thought');
  });
  it('never carries the selection into another repository', async () => {
    await render();
    await open();
    expect($('#pr-detail')).not.toBeNull();
    await render({ repoPath: '/b' });
    expect($('#pr-detail')).toBeNull();
    expect(calls('repo_pr_comments')).toEqual([{ host: at('a'), number: 1 }]);
  });
  it('closes when origin is another repository by now, and until then writes to the one shown', async () => {
    await render();
    await open();
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'hello');
    handlers.integrations_status = () => ({ provider: 'github', repo: null, has_token: true, host: at('other') });
    const news = deferred<PullRequest[]>();
    handlers.repo_pulls = () => news.promise;
    handlers.repo_pr_comment = () => { throw 'nope'; };
    await render({ poll: 1 });
    await click($('#btn-pr-comment'));
    expect(calls('repo_pr_comment')).toEqual([{ host: at('a'), number: 1, body: 'hello' }]);
    await act(async () => news.resolve([pull(1)]));
    await settle();
    expect($('#pr-detail')).toBeNull();
    await open();
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('');
  });
  it('merges once, in the repository it was opened from', async () => {
    const merging = deferred<void>();
    handlers.repo_pr_merge = () => merging.promise;
    await render();
    await open();
    await type($<HTMLSelectElement>('#pr-merge-method'), 'squash');
    await click($('#btn-pr-merge'));
    await click($('#btn-pr-merge'));
    expect(shell.confirm).toHaveBeenCalledOnce();
    expect(calls('repo_pr_merge')).toEqual([{ host: at('a'), number: 1, method: 'squash', head: 'aaa' }]);
    await act(async () => merging.resolve());
    await settle();
    expect($('#pr-detail')).toBeNull();
    expect(calls('repo_pulls')).toHaveLength(2);
  });
  it('says that a merge is queued, and reads it again', async () => {
    handlers.repo_pr_merge = () => 'queued';
    handlers.repo_pr = () => pull(1, { title: 'Now' });
    await render();
    await open();
    await click($('#btn-pr-merge'));
    await settle();
    expect(shell.toast.mock.calls).toEqual([['toasts.prQueued {"number":1}']]);
    expect(calls('repo_pr')).toEqual([{ host: at('a'), number: 1 }]);
    expect([$('#pr-detail-head strong').textContent, $('#btn-pr-merge') !== null]).toEqual(['Now', true]);
    expect(calls('repo_pulls')).toHaveLength(1);
  });
  it('keeps the keyboard while it merges, and has it in the list afterwards', async () => {
    const merging = deferred<void>();
    handlers.repo_pr_merge = () => merging.promise;
    await render();
    await open();
    const button = $<HTMLButtonElement>('#btn-pr-merge');
    button.focus();
    await click(button);
    // A button that is disabled gives it away.
    expect([button.disabled, button.getAttribute('aria-disabled')]).toEqual([false, 'true']);
    expect(document.activeElement).toBe(button);
    await act(async () => merging.resolve());
    await settle();
    expect($('#pr-detail')).toBeNull();
    expect(document.activeElement).toBe($('#pulls-panel'));
    // Who is somewhere else stays there.
    await open();
    $('#btn-pulls-refresh').focus();
    await click($('#btn-pr-merge'));
    await settle();
    expect(document.activeElement).toBe($('#btn-pulls-refresh'));
  });
  it('keeps the keyboard on the button that sends a review or a comment', async () => {
    handlers.repo_pr = () => pull(1);
    await render();
    await open();
    for (const [name, field, command] of [
      ['#btn-review-approve', '#pr-review-input', 'repo_pr_review'], ['#btn-review-changes', '#pr-review-input', 'repo_pr_review'],
      ['#btn-review-comment', '#pr-review-input', 'repo_pr_review'], ['#btn-pr-comment', '#pr-comment-input', 'repo_pr_comment'],
    ] as const) {
      const sending = deferred<void>();
      handlers[command] = () => sending.promise;
      await type($<HTMLTextAreaElement>(field), 'text');
      const button = $<HTMLButtonElement>(name);
      const before = calls(command).length;
      const state = () => [button.disabled, button.getAttribute('aria-disabled'), document.activeElement === button, calls(command).length - before];
      button.focus();
      await click(button);
      await click(button);
      expect([name, ...state()]).toEqual([name, false, 'true', true, 1]);
      await act(async () => sending.resolve());
      await settle();
      // Without a text there is nothing to change.
      expect([name, ...state()]).toEqual([name, false, String(name === '#btn-review-changes'), true, 1]);
      expect($<HTMLTextAreaElement>(field).value).toBe('');
    }
  });
  it('leaves what was opened meanwhile when a merge answers late', async () => {
    const elsewhere = async (merging: { resolve: (value: void) => void }) => {
      await open();
      await act(async () => merging.resolve());
      await settle();
      expect($('#pr-detail-head strong').textContent).toBe('PR 1');
    };
    // `origin` is another repository by now.
    let merging = deferred<void>();
    handlers.repo_pr_merge = () => merging.promise;
    await render();
    await open();
    await click($('#btn-pr-merge'));
    handlers.integrations_status = () => ({ provider: 'github', repo: null, has_token: true, host: at('other') });
    await render({ poll: 1 });
    await elsewhere(merging);
    // Another tab is in front.
    merging = deferred<void>();
    await click($('#btn-pr-merge'));
    handlers.integrations_status = provider('github');
    await render({ repoPath: '/b' });
    await elsewhere(merging);
    // Another one of the same list.
    merging = deferred<void>();
    await click($('#btn-pr-merge'));
    await open(1);
    await act(async () => merging.resolve());
    await settle();
    expect($('#pr-detail-head strong').textContent).toBe('PR 2');
  });
  it('says when a review was about older commits', async () => {
    handlers.repo_pr_review = () => null;
    handlers.repo_pr = () => { throw 'offline'; };
    await render();
    await open();
    await click($('#btn-review-approve'));
    await settle();
    expect(shell.toast.mock.calls).toEqual([['toasts.reviewSubmitted {"state":"tabs.pulls.stateApproved"}']]);
    handlers.repo_pr = () => pull(1, { head_commit: 'bbb', title: 'Now' });
    await click($('#btn-review-approve'));
    await settle();
    expect(calls('repo_pr')).toEqual([{ host: at('a'), number: 1 }, { host: at('a'), number: 1 }]);
    expect(shell.toast).toHaveBeenLastCalledWith('toasts.reviewOutdated');
    expect([$('#pr-detail-head strong').textContent, $('#pr-new-commits') !== null]).toEqual(['Now', true]);
    shell.toast.mockClear();
    await click($('#btn-review-approve'));
    await settle();
    expect(calls('repo_pr_review').at(-1)).toMatchObject({ head: 'bbb' });
    expect(shell.toast).toHaveBeenCalledOnce();
  });
  it('merges nothing whose commits are not known', async () => {
    handlers.repo_pulls = () => [pull(1, { head_commit: null })];
    handlers.repo_pr = () => pull(1, { head_commit: null });
    handlers.repo_pr_merge = () => null;
    await render();
    await open();
    await click($('#btn-pr-merge'));
    await settle();
    expect(shell.toast.mock.calls).toEqual([[UNKNOWN_COMMITS, true]]);
    expect(shell.confirm).not.toHaveBeenCalled();
    handlers.repo_pr = () => pull(1, { head_commit: 'bbb', title: 'Now' });
    shell.confirm.mockResolvedValue(false);
    await click($('#btn-pr-merge'));
    await settle();
    expect(shell.confirm).toHaveBeenLastCalledWith(expect.objectContaining({ message: expect.stringContaining('"title":"Now"') }));
    expect($('#pr-detail-head strong').textContent).toBe('Now');
    shell.confirm.mockResolvedValue(true);
    await click($('#btn-pr-merge'));
    await settle();
    expect(calls('repo_pr_merge')).toEqual([{ host: at('a'), number: 1, method: 'merge', head: 'bbb' }]);
    // It was merged meanwhile.
    handlers.repo_pr = () => pull(1, { head_commit: 'bbb', state: 'merged' });
    await open();
    await click($('#btn-pr-merge'));
    await settle();
    expect(shell.confirm).toHaveBeenCalledTimes(2);
    expect($('#btn-pr-merge')).toBeNull();
  });
  it('shows how it is by now when a merge or a review is refused', async () => {
    for (const button of ['#btn-pr-merge', '#btn-review-approve']) {
      handlers.repo_pr_merge = handlers.repo_pr_review = () => { throw 'not mergeable'; };
      handlers.repo_pr = () => { throw 'offline'; };
      await render({ revision: props.revision + 1 });
      if (!$('#pr-detail')) await open();
      await click($(button));
      await settle();
      expect($('#btn-pr-merge')).not.toBeNull();
      handlers.repo_pr = () => pull(1, { state: 'merged' });
      await click($(button));
      await settle();
      expect(calls('repo_pr').at(-1)).toEqual({ host: at('a'), number: 1 });
      expect([$('#btn-pr-merge'), $('#btn-review-approve'), $('#pr-detail') !== null]).toEqual([null, null, true]);
      expect(document.querySelectorAll('.pulls-row.selected .pr-glyph.merged')).toHaveLength(1);
      expect(shell.toast).toHaveBeenLastCalledWith('not mergeable', true);
    }
    // The next list knows better.
    await render({ poll: 1 });
    expect($('#btn-pr-merge')).not.toBeNull();
  });
  it('looks at the open one when the list is without it, and keeps what is written', async () => {
    await render();
    await open();
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'half a thought');
    expect(calls('repo_pr')).toEqual([]);
    handlers.repo_pulls = () => [pull(2)];
    handlers.repo_pr = () => { throw 'offline'; };
    await render({ poll: 1 });
    await settle();
    expect(calls('repo_pr')).toHaveLength(1);
    expect($('#btn-pr-merge')).not.toBeNull();
    handlers.repo_pr = () => pull(1, { state: 'closed' });
    await render({ poll: 2 });
    await settle();
    expect($('#btn-pr-merge')).toBeNull();
    expect(texts('.pulls-num')).toEqual(['#1', '#2']);
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('half a thought');
    expect(shell.toast).not.toHaveBeenCalled();
  });
  it('never takes what it was told of another repository for the open one', async () => {
    handlers.repo_pr_merge = () => { throw 'not mergeable'; };
    const late = deferred<PullRequest>();
    handlers.repo_pr = () => late.promise;
    await render();
    await open();
    await click($('#btn-pr-merge'));
    await settle();
    handlers.integrations_status = () => ({ provider: 'github', repo: null, has_token: true, host: at('other') });
    await render({ poll: 1 });
    await open();
    await act(async () => late.resolve(pull(1, { state: 'merged', title: 'Before' })));
    expect(calls('repo_pr')).toHaveLength(1);
    expect([$('#pr-detail-head strong').textContent, $('#btn-pr-merge') !== null]).toEqual(['PR 1', true]);
  });
  it('merges and reviews what was seen, and says when there are new commits', async () => {
    const asked = deferred<boolean>();
    shell.confirm.mockImplementation(() => asked.promise);
    handlers.repo_pr_merge = () => { throw 'new commits'; };
    handlers.repo_pr_review = () => null;
    handlers.repo_pr = () => pull(1, { head_commit: 'bbb' });
    await render();
    await open();
    await click($('#btn-pr-merge'));
    expect($('#pr-new-commits')).toBeNull();
    // They come while the question is there.
    handlers.repo_pulls = () => [pull(1, { head_commit: 'bbb' })];
    await render({ poll: 1 });
    await settle();
    expect($('#pr-new-commits').textContent).toBe('tabs.pulls.newCommits');
    await act(async () => asked.resolve(true));
    await settle();
    expect(calls('repo_pr_merge')).toEqual([{ host: at('a'), number: 1, method: 'merge', head: 'aaa' }]);
    await click($('#btn-review-approve'));
    expect(calls('repo_pr_review')).toEqual([{ host: at('a'), number: 1, reviewState: 'approve', body: '', head: 'bbb' }]);
  });
  it('does not merge without confirmation', async () => {
    shell.confirm.mockResolvedValue(false);
    await render();
    await open();
    await click($('#btn-pr-merge'));
    expect(calls('repo_pr_merge')).toEqual([]);
    expect($<HTMLButtonElement>('#btn-pr-merge').disabled).toBe(false);
  });
  it('says when it shows only the newest comments', async () => {
    const comments = ['1', '2'].map(id => ({ id, author: { login: 'cat', avatar_url: null }, body: 'x', created_at: '' }));
    handlers.repo_pr_comments = () => ({ comments, has_more: true });
    await render();
    await open();
    expect(document.querySelectorAll('.pr-comment')).toHaveLength(2);
    expect(texts('#pr-comments > .hint')).toEqual(['common.moreComments {"n":2}']);
  });
  it('keeps a failed comment, sends one per click, and keeps drafts with their PR', async () => {
    handlers.repo_pr_comment = () => { throw 'nope'; };
    await render();
    await open();
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'hello');
    await click($('#btn-pr-comment'));
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('hello');
    const sending = deferred<void>();
    handlers.repo_pr_comment = () => sending.promise;
    await click($('#btn-pr-comment'));
    await click($('#btn-pr-comment'));
    expect(calls('repo_pr_comment')).toHaveLength(2);
    await act(async () => sending.resolve());
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('');
    await type($<HTMLTextAreaElement>('#pr-comment-input'), 'for one');
    await open(1);
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('');
    // Closed and opened again while it is on its way, it is not sent again.
    await open();
    const slow = deferred<void>();
    handlers.repo_pr_comment = () => slow.promise;
    await click($('#btn-pr-comment'));
    await open(1);
    await open();
    expect([$<HTMLTextAreaElement>('#pr-comment-input').value, $('#btn-pr-comment').getAttribute('aria-disabled')]).toEqual(['for one', 'true']);
    await act(async () => slow.reject('nope'));
    expect([$<HTMLTextAreaElement>('#pr-comment-input').value, $('#btn-pr-comment').getAttribute('aria-disabled')]).toEqual(['for one', 'false']);
  });
  it("labels the backend's changesrequested reviews and requires a body to request changes", async () => {
    handlers.repo_pr_reviews = () => [{ id: 1, author: { login: 'bob' }, state: 'changesrequested', body: 'fix', submitted_at: '' }];
    handlers.repo_pr_review = () => null;
    await render();
    await open();
    expect(texts('.review-badge')).toEqual(['tabs.pulls.stateChangesRequested']);
    expect($('#btn-review-changes').getAttribute('aria-disabled')).toBe('true');
    await click($('#btn-review-changes'));
    expect(calls('repo_pr_review')).toEqual([]);
    await type($<HTMLTextAreaElement>('#pr-review-input'), 'tests');
    await click($('#btn-review-changes'));
    expect(calls('repo_pr_review')).toEqual([{ host: at('a'), number: 1, reviewState: 'request_changes', body: 'tests', head: 'aaa' }]);
  });
  it('walks the stack and hides provider-specific actions elsewhere', async () => {
    handlers.repo_pr_stack = ({ number }) => ({ parent: number === 1 ? pull(7) : null, children: [] });
    await render();
    await open();
    await click($('.pr-stack-row'));
    await settle();
    expect($('#pr-detail-head strong').textContent).toBe('PR 7');
    handlers.integrations_status = provider('gitlab');
    await render({ revision: 1 });
    await open();
    expect($('#pr-review-section')).toBeNull();
    expect([...$<HTMLSelectElement>('#pr-merge-method').options].map(option => option.value)).toEqual(['merge', 'squash']);
  });
  it('reviews on Codeberg, which has no stacks', async () => {
    handlers.integrations_status = provider('codeberg');
    await render();
    await open();
    expect([$('#pr-review-section') !== null, $('#pr-stack-section')]).toEqual([true, null]);
    expect(calls('repo_pr_stack')).toEqual([]);
  });
  it('opens the PR handed over by the Focus feed', async () => {
    await render({ jump: { repoPath: '/a', host: at('A'), pr: pull(42, { state: 'merged' }) } });
    expect($('#pr-detail-head strong').textContent).toBe('PR 42');
    expect($('#btn-pr-merge')).toBeNull();
  });
  it('opens nothing when origin is another repository than the Focus feed had, also with the same number', async () => {
    await render({ jump: { repoPath: '/a', host: at('before'), pr: pull(1, { title: 'Elsewhere' }) } });
    await settle();
    expect($('#pr-detail')).toBeNull();
    expect(texts('.pulls-title')).toEqual(['PR 1', 'PR 2']);
    expect(shell.toast.mock.calls).toEqual([[expect.stringContaining('"repo":"o/before"')]]);
    expect(calls('repo_pr_comments')).toEqual([]);
  });
  it('reads the list again when the Focus feed knew origin better', async () => {
    await render();
    handlers.integrations_status = () => ({ provider: 'github', repo: null, has_token: true, host: at('other') });
    handlers.repo_pulls = () => [pull(1, { title: 'Another one' })];
    await render({ jump: { repoPath: '/a', host: at('other'), pr: pull(1, { title: 'Another one' }) } });
    await settle();
    expect(texts('.pulls-title')).toEqual(['Another one']);
    expect(calls('repo_pr_comments')).toEqual([{ host: at('other'), number: 1 }]);
    expect(shell.toast).not.toHaveBeenCalled();
  });
  it('forgets what was open while origin changed behind another tab', async () => {
    await render();
    await open();
    await render({ repoPath: '/b' });
    handlers.integrations_status = () => ({ provider: 'github', repo: null, has_token: true, host: at('other') });
    await render({ repoPath: '/a' });
    await settle();
    expect($('#pr-detail')).toBeNull();
    expect(calls('repo_pr_comments')).toHaveLength(1);
  });
});

describe('hover card', () => {
  it('appears after a delay and leaves with the pointer', async () => {
    await render();
    vi.useFakeTimers();
    try {
      const row = document.querySelectorAll('.pulls-row')[1];
      await act(async () => { row.dispatchEvent(new MouseEvent('mouseover', { bubbles: true })); });
      expect($('.gg-tooltip')).toBeNull();
      await act(async () => { vi.advanceTimersByTime(300); });
      expect(texts('.detail-card-facts dd').slice(0, 4)).toEqual(['tooltip.draft', 'topic', 'main', 'bob']);
      expect($('.detail-card-body code').textContent).toBe('x');
      await act(async () => { row.dispatchEvent(new MouseEvent('mouseout', { bubbles: true, relatedTarget: document.body })); });
      expect($('.gg-tooltip')).toBeNull();
    } finally { vi.useRealTimers(); }
  });
});

describe('focus feed', () => {
  it('reloads when the open repositories change and hands over the clicked PR', async () => {
    const item = { repo_path: '/a', repo_name: 'a', host: at('a'), pr: pull(3) };
    handlers.focus_prs = ({ paths }) => paths.length > 1 ? { items: [], notes: [{ repo_path: '/b', text: 'b: not connected' }] } : { items: [item], notes: [] };
    const onJump = vi.fn();
    const show = async (repoPaths: string[], active = true, poll = 0) => { act(() => mount(host.host, <FocusFeed shell={shell} active={active} repoPaths={repoPaths} revision={0} poll={poll} onJump={onJump}/>)); await settle(); };
    await show(['/a'], false);
    expect(shell.invoke).not.toHaveBeenCalled();
    await show(['/a']);
    await show(['/a']); // same set: no new request
    expect(calls('focus_prs')).toHaveLength(1);
    await click($('.focus-row'));
    expect(onJump).toHaveBeenCalledWith(item);
    await show(['/a', '/b']);
    expect(texts('.focus-note')).toEqual(['b: not connected']);
    expect($('#focus-notice')).toBeNull();
    handlers.focus_prs = () => { throw 'offline'; };
    await show(['/a', '/b'], true, 1);
    expect([texts('.focus-note'), $('#focus-notice')]).toEqual([['b: not connected'], null]);
  });
});
