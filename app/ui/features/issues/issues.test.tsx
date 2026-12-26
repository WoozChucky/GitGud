import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import type { Host, Issue } from '../../shared/hosting';
import { $, click, createHost, deferred, fakeShell, press, settle, texts, type, type Handler } from '../../test-utils';
import { forgetUnsent } from '../../shared/unsent';
import { issueBranch, IssuesPanel, type IssuesPanelProps } from './IssuesPanel';

const at: Host = { profile: 'default', provider: 'github', server: null, repo: { owner: 'o', name: 'r' }, login: 'x' };
const user = (login: string) => ({ login, avatar_url: null });
const issue = (number: number, patch: Partial<Issue> = {}): Issue => ({
  number, title: 'Issue ' + number, state: 'open', status: null, kind: null, author: user('ann'), assignees: [], body: '',
  created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-02T00:00:00Z', url: 'https://x/' + number, labels: [], ...patch,
});
let host: ReturnType<typeof createHost>;
let handlers: Record<string, Handler>;
let shell: ReturnType<typeof fakeShell>;
let props: IssuesPanelProps;
const render = async (patch: Partial<IssuesPanelProps> = {}) => {
  props = { ...props, ...patch };
  act(() => mount(host.host, <IssuesPanel {...props}/>));
  await settle();
};
const calls = (command: string) => shell.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
const openFirst = async () => { await click($('.issue-row')); await settle(); };

beforeEach(() => {
  host = createHost();
  forgetUnsent('default');
  handlers = {
    integrations_status: () => ({ provider: 'github', repo: { owner: 'o', name: 'r' }, has_token: true, host: at }),
    repo_issues: () => [
      issue(12, { title: 'Crash', labels: [{ name: 'bug', color: 'ff0000' }], assignees: [user('bob')], body: 'It **breaks**\nhere <!-- hint -->' }),
      issue(7, { status: 'Active', kind: 'Epic' }),
    ],
    repo_issue_comments: () => ({ comments: [{ id: '1', author: user('cat'), body: 'see `main`', created_at: '' }], has_more: false }),
    open_in_browser: () => null,
  };
  shell = fakeShell(handlers);
  props = { shell, repoPath: '/a', active: true, revision: 0, poll: 0, onCount: vi.fn(), onCreateBranch: vi.fn() };
});
afterEach(() => host.dispose());

describe('issue list', () => {
  it('requests nothing until its section is open, then lists and filters', async () => {
    await render({ active: false });
    expect(shell.invoke).not.toHaveBeenCalled();
    await render({ active: true });
    expect(calls('repo_issues')).toEqual([{ host: at, stateFilter: 'open', limit: 100 }]);
    expect(props.onCount).toHaveBeenLastCalledWith(2);
    for (const [query, found] of [['BUG', ['#12']], ['bob', ['#12']], ['#7', ['#7']], ['epic', ['#7']], ['zzz', []]] as const) {
      await type($<HTMLInputElement>('#issues-search'), query);
      expect(texts('.pulls-num')).toEqual(found);
    }
    await click(document.querySelectorAll('.issues-state')[1]);
    await settle();
    expect(calls('repo_issues')[1]).toEqual({ host: at, stateFilter: 'closed', limit: 100 });
  });

  it('takes in news quietly: no flash, and a failure changes nothing', async () => {
    await render();
    await openFirst();
    await type($<HTMLTextAreaElement>('#issue-comment-input'), 'half a thou');
    const news = deferred<Issue[]>();
    handlers.repo_issues = () => news.promise;
    await render({ poll: 1 });
    expect(texts('.issue-row .pulls-num')).toEqual(['#12', '#7']);
    await act(async () => news.resolve([issue(13), issue(12, { title: 'Crash on start' })]));
    await settle();
    expect(texts('.issue-row .pulls-num')).toEqual(['#13', '#12']);
    expect($('#issue-dialog h3').textContent).toContain('Crash on start');
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('half a thou');
    handlers.repo_issues = () => { throw 'offline'; };
    await render({ poll: 2 });
    expect(texts('.issue-row .pulls-num')).toEqual(['#13', '#12']);
    // Asking for it is different: then the failure shows.
    await click($('#btn-issues-refresh'));
    await settle();
    expect(texts('.empty-state-hint')).toEqual(['offline']);
  });
});

describe('an issue that somebody else changes', () => {
  const lists = (open: Issue[], closed: () => Issue[] | Promise<Issue[]>) => {
    handlers.repo_issues = args => (args as { stateFilter: string }).stateFilter === 'open' ? open : closed();
  };
  const status = () => texts('#issue-facts dd')[0];

  it('says that it was closed, and keeps what is written', async () => {
    await render();
    await openFirst();
    await type($<HTMLTextAreaElement>('#issue-comment-input'), 'half a thou');
    // Only not listed any more: nobody can say why.
    lists([issue(7)], () => []);
    await render({ poll: 1 });
    expect(calls('repo_issues').at(-1)).toEqual({ host: at, stateFilter: 'closed', limit: 100 });
    expect(status()).toBe('tabs.pulls.stateOpen');
    lists([issue(7)], () => [issue(12, { state: 'closed' })]);
    await render({ poll: 2 });
    expect(status()).toBe('tabs.pulls.stateClosed');
    expect(shell.toast).toHaveBeenCalledTimes(1);
    expect(String(shell.toast.mock.calls[0][0])).toContain('tabs.issues.nowClosed');
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('half a thou');
    // It is known now, and not asked for again.
    const asked = calls('repo_issues').length;
    await render({ poll: 3 });
    expect(calls('repo_issues')).toHaveLength(asked + 1);
    expect(status()).toBe('tabs.pulls.stateClosed');
    lists([issue(12)], () => []);
    await render({ poll: 4 });
    expect(status()).toBe('tabs.pulls.stateOpen');
  });

  it('does not open its dialog again when the answer is late', async () => {
    await render();
    await openFirst();
    const late = deferred<Issue[]>();
    lists([issue(7)], () => late.promise);
    await render({ poll: 1 });
    await press($('#issue-body'), 'Escape');
    await act(async () => late.resolve([issue(12, { state: 'closed' })]));
    await settle();
    expect($('#issue-dialog')).toBeNull();
    expect(shell.toast).not.toHaveBeenCalled();
  });
});

describe('an origin that becomes another repository', () => {
  const other: Host = { ...at, repo: { owner: 'example', name: 'other' } };
  const goTo = (host: Host) => { handlers.integrations_status = () => ({ provider: 'github', repo: host.repo, has_token: true, host }); };

  // As news in the background and as a list that somebody waits for.
  it.each([{ poll: 1 }, { revision: 1 }])('closes the dialog, and opens none for the same number there: %o', async change => {
    await render();
    await openFirst();
    await type($<HTMLTextAreaElement>('#issue-comment-input'), 'for the first one');
    goTo(other);
    handlers.repo_issues = () => [issue(12, { title: 'Quite another' })];
    await render(change);
    expect(texts('.issue-row .pulls-title')).toEqual(['Quite another']);
    expect($('#issue-dialog')).toBeNull();
    await render({ poll: 2 });
    expect($('#issue-dialog')).toBeNull();
    // What was written is not for that one.
    await openFirst();
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('');
    await press($('#issue-body'), 'Escape');
    goTo(at);
    await render({ poll: 3 });
    expect($('#issue-dialog')).toBeNull();
    await openFirst();
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('for the first one');
  });

  it('asks nothing there about the one that was open', async () => {
    await render();
    await openFirst();
    goTo(other);
    handlers.repo_issues = () => [issue(3)];
    await render({ poll: 1 });
    expect(calls('repo_issues').filter(args => (args as { stateFilter: string }).stateFilter === 'closed')).toEqual([]);
    expect(calls('repo_issue_comments').every(args => (args as { host: Host }).host === at)).toBe(true);
  });
});

describe('comments that are not all read', () => {
  it('says what is known of them', async () => {
    const some = { id: '1', author: user('cat'), body: 'x', created_at: '' };
    handlers.repo_issue_comments = () => ({ comments: [some], has_more: true });
    await render();
    await openFirst();
    expect(texts('#issue-comments > .hint')).toEqual(['common.moreComments {"n":1}']);
    handlers.repo_issue_comments = () => ({ comments: [], has_more: true });
    await render({ poll: 1 });
    expect(texts('#issue-comments > .hint')).toEqual(['common.olderComments']);
  });
});

describe('hover card', () => {
  it('shows the description formatted, with readable labels', async () => {
    await render();
    vi.useFakeTimers();
    try {
      await act(async () => { $('.issue-row').dispatchEvent(new MouseEvent('mouseover', { bubbles: true })); });
      await act(async () => { vi.advanceTimersByTime(300); });
    } finally { vi.useRealTimers(); }
    expect($('.detail-card-body strong').textContent).toBe('breaks');
    expect(texts('.detail-card-facts dd').slice(0, 4)).toEqual(['tabs.pulls.stateOpen', 'bug', 'bob', 'ann']);
    expect($('.detail-card .gg-chip').style.color).toBe('rgb(0, 0, 0)');
  });
});

describe('issue dialog', () => {
  it('shows the issue formatted and closes with Escape, keeping an unsent comment', async () => {
    await render();
    await openFirst();
    expect($('#issue-body strong').textContent).toBe('breaks');
    expect($('#issue-body .md').textContent).not.toContain('hint');
    expect(texts('#issue-facts dd')).toEqual(['tabs.pulls.stateOpen', 'bug', 'Bbob', 'Aannat 2026-01-01T00:00:00Z']);
    expect(texts('#issue-comments code')).toEqual(['main']);
    await type($<HTMLTextAreaElement>('#issue-comment-input'), 'draft');
    await press($('#issue-comment-input'), 'Escape');
    expect($('#issue-dialog')).toBeNull();
    await openFirst();
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('draft');
    handlers.repo_issue_comment = () => null;
    await click($('#btn-issue-comment'));
    await settle();
    expect(calls('repo_issue_comment')).toEqual([{ host: at, number: 12, body: 'draft' }]);
    expect($<HTMLTextAreaElement>('#issue-comment-input').value).toBe('');
    await click($('#btn-issue-open'));
    expect(calls('open_in_browser')).toEqual([{ url: 'https://x/12' }]);
  });

  it('hands over a branch name and gets out of the way', async () => {
    await render();
    await openFirst();
    await click($('#btn-issue-branch'));
    expect(props.onCreateBranch).toHaveBeenCalledWith('12-crash');
    expect($('#issue-dialog')).toBeNull();
  });

  it('makes branch names git accepts', () => {
    expect(issueBranch({ number: 5, title: 'Menú: "Save as…" ~fails~ [Windows]' })).toBe('5-menu-save-as-fails-windows');
    expect(issueBranch({ number: 5, title: '???' })).toBe('5');
    const long = issueBranch({ number: 5, title: 'word '.repeat(40) });
    expect([long.length <= 51, long.endsWith('-word')]).toEqual([true, true]);
  });
});
