import type { IconName } from '../../shared/Icon';
import type { Comment, Label, UserRef } from '../../shared/hosting';
import type { Shell } from '../../shared/shell';

export type TrackerIssue = {
  key: string; title: string; state: 'open' | 'closed';
  status: string; status_category: string; issue_type: string;
  project_key: string; project_name: string;
  author: UserRef; assignee: UserRef | null;
  created_at: string; updated_at: string; url: string;
  labels: Label[]; description: string | null;
  transitions: Array<{ id: string; name: string; to_status: string }>;
};
export type TrackerComment = Comment;
/** The account at Jira or Trello that issues were loaded with. As with `Host`. */
export type TrackerAccount = { profile: string; tracker: string; site: string | null; login: string };
export type TrackerQuery = { mine: boolean; state: 'open' | 'closed' | 'all'; project: string; text: string };
export type Board = { id: string; name: string };

export type TrackerConfig = {
  id: 'jira' | 'trello';
  icon: IconName;
  /** Jira filters by assignee and a typed project; Trello by a board picker. */
  hasBoards: boolean;
  /** Trello ids are opaque hex, not worth showing. */
  showKey: boolean;
  chipClasses: Record<string, string>;
  keys: { empty: string; noTransitions: string; open: string };
  list: (shell: Shell, account: TrackerAccount, query: TrackerQuery, board: string | null) => Promise<TrackerIssue[]>;
  transition: (shell: Shell, account: TrackerAccount, key: string, id: string) => Promise<unknown>;
  transitionLabel: (transition: TrackerIssue['transitions'][number]) => string;
  transitionedMessage: (shell: Shell, issue: TrackerIssue, transition: TrackerIssue['transitions'][number]) => string;
  meta: (shell: Shell, issue: TrackerIssue, boardName: string) => string[];
};

const LIMIT = 50;

export const TRACKERS: Record<TrackerConfig['id'], TrackerConfig> = {
  jira: {
    id: 'jira',
    icon: 'jira',
    hasBoards: false,
    showKey: true,
    chipClasses: { new: 'new', indeterminate: 'indeterminate', done: 'done' },
    keys: { empty: 'tabs.jira.noIssues', noTransitions: 'tabs.jira.noTransitions', open: 'tabs.jira.openOnJira' },
    list: (shell, account, query) => shell.invoke('jira_list', {
      account, mine: query.mine, stateFilter: query.state, project: query.project || null, text: query.text || null, limit: LIMIT,
    }),
    transition: (shell, account, key, transitionId) => shell.invoke('jira_transition', { account, key, transitionId }),
    transitionLabel: transition => transition.name + ' → ' + transition.to_status,
    transitionedMessage: (shell, issue, transition) => shell.t('tabs.jira.transitioned', { key: issue.key, status: transition.to_status }),
    meta: (shell, issue) => [
      `${issue.project_name} (${issue.project_key})`,
      issue.status,
      issue.assignee?.login ?? shell.t('tabs.jira.unassigned'),
      shell.t('tabs.pulls.by', { author: issue.author.login }),
      shell.formatTime(issue.updated_at),
    ],
  },
  trello: {
    id: 'trello',
    icon: 'trello',
    hasBoards: true,
    showKey: false,
    chipClasses: { open: 'new', done: 'done' },
    keys: { empty: 'tabs.trello.noCards', noTransitions: 'tabs.trello.noLists', open: 'tabs.trello.openOnTrello' },
    list: (shell, account, query, board) => shell.invoke('trello_list', { account, board, stateFilter: query.state, text: query.text || null, limit: LIMIT }),
    transition: (shell, account, key, listId) => shell.invoke('trello_move', { account, key, listId }),
    transitionLabel: transition => transition.name,
    transitionedMessage: (shell, _issue, transition) => shell.t('tabs.trello.moved', { status: transition.name }),
    meta: (shell, issue, boardName) => [
      boardName,
      issue.status,
      issue.assignee?.login ?? shell.t('tabs.trello.noMembers'),
      shell.formatTime(issue.updated_at),
    ],
  },
};
