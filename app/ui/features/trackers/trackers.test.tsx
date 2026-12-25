import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, deferred, fakeShell, press, settle, texts, type, type Handler } from '../../test-utils';
import type { TrackerAccount, TrackerIssue } from './config';
import { TrackerPanel, type TrackerPanelProps } from './TrackerPanel';

const account = (tracker: string): TrackerAccount => ({ profile: 'default', tracker, site: null, login: 'x' });
const issue = (key: string, patch: Partial<TrackerIssue> = {}): TrackerIssue => ({
  key, title: 'Issue ' + key, state: 'open', status: 'To Do', status_category: 'new', issue_type: 'Bug', project_key: 'GUD', project_name: 'GitGud',
  author: { login: 'ann', avatar_url: null }, assignee: null, created_at: '', updated_at: '2026-01-01T00:00:00Z', url: 'https://x/' + key,
  labels: [], description: null, transitions: [{ id: '11', name: 'Start', to_status: 'Doing' }, { id: '12', name: 'Finish', to_status: 'Done' }], ...patch,
});
let host: ReturnType<typeof createHost>;
let handlers: Record<string, Handler>;
let shell: ReturnType<typeof fakeShell>;
let props: TrackerPanelProps;
const render = async (patch: Partial<TrackerPanelProps> = {}) => {
  props = { ...props, ...patch };
  act(() => mount(host.host, <TrackerPanel {...props}/>));
  await settle();
};
const calls = (command: string) => shell.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

beforeEach(() => {
  localStorage.clear();
  host = createHost();
  handlers = {
    jira_status: () => ({ account: account('jira') }), jira_list: () => [issue('GUD-1'), issue('GUD-2')],
    jira_issue: ({ key }) => issue(key), jira_list_comments: () => ({ comments: [], has_more: false }),
    trello_status: () => ({ account: account('trello') }), trello_boards: () => [{ id: 'b1', name: 'One' }, { id: 'b2', name: 'Two' }],
    trello_list: () => [issue('c1', { status_category: 'open' })], trello_issue: ({ key }) => issue(key), trello_list_comments: () => ({ comments: [], has_more: false }),
  };
  shell = fakeShell(handlers);
  props = { tracker: 'jira', shell, active: true, revision: 0, onCount: vi.fn() };
});
afterEach(() => host.dispose());

describe('Jira', () => {
  it('applies typed filters on Enter and reloads for the same filters', async () => {
    await render();
    await type($<HTMLInputElement>('#jira-project'), ' GUD ');
    expect(calls('jira_list')).toHaveLength(1);
    await press($('#jira-project'), 'Enter');
    await press($('#jira-project'), 'Enter');
    await settle();
    expect(calls('jira_list')).toHaveLength(3);
    expect(calls('jira_list')[2]).toEqual({ account: account('jira'), mine: true, stateFilter: 'open', project: 'GUD', text: null, limit: 50 });
  });
  it('drops a slow response for the previous filter', async () => {
    const slow = deferred<TrackerIssue[]>();
    handlers.jira_list = ({ mine }) => mine ? slow.promise : [issue('ALL-1')];
    await render();
    await click(document.querySelectorAll('.jira-mine')[1]);
    await settle();
    await act(async () => slow.resolve([issue('OLD-1')]));
    expect(texts('.jira-key')).toEqual(['ALL-1']);
  });
  it('offers to connect, then loads once connected', async () => {
    handlers.jira_status = () => ({ account: null });
    await render();
    await click($('#btn-jira-connect'));
    expect(shell.openSettings).toHaveBeenCalledWith('integrations');
    expect(props.onCount).toHaveBeenLastCalledWith(null);
    handlers.jira_status = () => ({ account: account('jira') });
    await render({ revision: 1 });
    expect(props.onCount).toHaveBeenLastCalledWith(2);
  });
  it('applies the chosen transition and reloads list and detail', async () => {
    handlers.jira_transition = () => null;
    await render();
    await click($('.pulls-row'));
    await settle();
    await type($<HTMLSelectElement>('#jira-transition-select'), '12');
    await click($('#btn-jira-transition'));
    await settle();
    expect(calls('jira_transition')).toEqual([{ account: account('jira'), key: 'GUD-1', transitionId: '12' }]);
    expect(shell.toast).toHaveBeenCalledWith('tabs.jira.transitioned {"key":"GUD-1","status":"Done"}');
    expect(calls('jira_list')).toHaveLength(2);
    expect(calls('jira_issue')).toHaveLength(2);
  });
  it('ignores a detail that arrives after another issue was opened', async () => {
    const slow = deferred<TrackerIssue>();
    handlers.jira_issue = ({ key }) => key === 'GUD-1' ? slow.promise : issue(key);
    await render();
    await click(document.querySelectorAll('.pulls-row')[0]);
    await click(document.querySelectorAll('.pulls-row')[1]);
    await act(async () => slow.resolve(issue('GUD-1')));
    await settle();
    expect($('#jira-detail-head strong').textContent).toBe('Issue GUD-2');
  });
});

describe('Trello', () => {
  it('restores the saved board and remembers a new choice', async () => {
    localStorage.setItem('gitgud.trello.board', 'b2');
    await render({ tracker: 'trello' });
    expect(calls('trello_list')).toEqual([{ account: account('trello'), board: 'b2', stateFilter: 'open', text: null, limit: 50 }]);
    await type($<HTMLSelectElement>('#trello-board'), 'b1');
    await settle();
    expect(localStorage.getItem('gitgud.trello.board')).toBe('b1');
    expect(calls('trello_list')[1]).toMatchObject({ board: 'b1' });
  });
  it('falls back to the first board when the saved one is gone', async () => {
    localStorage.setItem('gitgud.trello.board', 'deleted');
    await render({ tracker: 'trello' });
    expect(calls('trello_list')).toMatchObject([{ board: 'b1' }]);
    expect($<HTMLSelectElement>('#trello-board').value).toBe('b1');
  });
  it('moves and comments on a card', async () => {
    handlers.trello_move = () => null;
    handlers.trello_add_comment = () => null;
    await render({ tracker: 'trello' });
    await click($('.pulls-row'));
    await settle();
    expect($('#trello-detail-meta').textContent).toMatch(/^One · To Do/);
    await type($<HTMLTextAreaElement>('#trello-comment-input'), 'hi');
    await click($('#btn-trello-comment'));
    await settle();
    expect(calls('trello_add_comment')).toEqual([{ account: account('trello'), key: 'c1', body: 'hi' }]);
    expect(calls('trello_list_comments')).toHaveLength(2);
    await click($('#btn-trello-transition'));
    expect(calls('trello_move')).toEqual([{ account: account('trello'), key: 'c1', listId: '11' }]);
  });
});
