import { vi } from 'vitest';
import type { Backend } from './backend';
import { OF_THE_ACTIVE_PROFILE, OTHER_PROFILE } from '../shared/refusals';
import type { Profile } from './app';

export const oid = (n: number) => n.toString(16).padStart(40, '0');
type Args = Record<string, any>;
/** The account of a profile at the host of o/r. */
export const hostOf = (profile: string) => ({ profile, provider: 'github' as const, server: null, repo: { owner: 'o', name: 'r' }, login: 'login of ' + profile });
type Handler = (args: Args) => unknown;
export const done = { code: 0, stdout: '', stderr: '' };

/** A backend with two small repositories and two profiles. Handlers can be
 * replaced per test; a command nobody expected fails loudly. */
export function fakeBackend() {
  const events: Record<string, Array<(payload: any) => void>> = {};
  const profile = (id: string, name: string): Profile => ({ id, name, color: '#61afef', git_name: '', git_email: '' });
  const state = {
    profiles: { active: 'default', profiles: [profile('default', 'Default'), profile('work', 'Work')] },
    sessions: { default: null, work: null } as Record<string, any>,
    recent: { default: ['/src/alpha', '/src/gone'], work: ['/office/api'] } as Record<string, string[]>,
    favorites: { default: ['/src/beta'], work: [] } as Record<string, string[]>,
    entries: [] as Args[],
    conflicts: [] as Args[],
    unexpected: [] as string[],
    remembered: { version: 1, imported: false, values: {} } as { version: number; imported: boolean; values: Record<string, unknown> },
  };
  const row = (n: number, extra: Args = {}) => ({
    oid: oid(n), lane: 0, parents: n < 3 ? [oid(n + 1)] : [], subject: 'Commit ' + n, author_name: 'Ann', author_email: 'ann@x', author_time: 1, refs: [], is_head: n === 1, ...extra,
  });
  const branch = (name: string, n: number, extra: Args = {}) => ({ name, oid: oid(n), upstream: null, ahead: 0, behind: 0, is_current: false, subject: 's', ...extra });
  /** What the answers to a refresh and to a click on a commit are made of. */
  const parts: Record<'branches' | 'remotes' | 'remoteBranches' | 'tags' | 'worktrees' | 'rebase' | 'cherryPick' | 'commitFiles', Handler> = {
    branches: () => [branch('main', 1, { is_current: true, upstream: 'origin/main', ahead: 1 }), branch('feat/search', 2), branch('feat/tree', 99)],
    remotes: () => [{ name: 'origin', url: 'https://github.com/o/r.git' }],
    remoteBranches: () => [{ name: 'main', remote: 'origin', oid: oid(1), subject: 's' }, { name: 'fix/bug', remote: 'origin', oid: oid(3), subject: 's' }],
    tags: () => [{ name: 'v1', annotated: false, oid: oid(3), subject: 's', date: '' }],
    worktrees: () => [], rebase: () => ({ in_progress: false }), cherryPick: () => ({ in_progress: false }),
    commitFiles: () => [{ path: 'src/a.ts', status: 'M' }],
  };
  const handlers: Record<string, Handler> = {
    list_profiles: () => state.profiles,
    create_profile: ({ draft }) => state.profiles = { ...state.profiles, profiles: [...state.profiles.profiles, { id: 'new', ...draft }] },
    switch_profile: ({ id }) => state.profiles = { ...state.profiles, active: id },
    get_settings: () => ({
      ui: { locale: 'en', display: { author_date: 'relative', graph_avatars: false }, confirm: {}, tools: {}, editor_profiles: [], sync: { minutes: 1 }, notify: { commits: true, pulls: true, issues: true } },
      session: state.sessions[state.profiles.active] ?? null,
    }),
    delete_profile: ({ id }) => state.profiles = { ...state.profiles, profiles: state.profiles.profiles.filter(other => other.id !== id) },
    set_session: ({ session, profile: id }) => { state.sessions[id] = session; },
    ui_state_all: () => state.remembered,
    ui_state_set: ({ key, value }) => {
      if (value === null) delete state.remembered.values[key];
      else state.remembered.values[key] = value;
    },
    ui_state_import: ({ values }) => state.remembered = { version: 1, imported: true, values: { ...values, ...state.remembered.values } },
    list_recent: () => state.recent[state.profiles.active] ?? [], list_favorites: () => state.favorites[state.profiles.active] ?? [], list_repos: () => [{ path: '/src/delta', name: 'delta' }],
    open_repo: ({ path }) => { if (path.includes('gone')) throw 'folder not found: ' + path; return { path: path.replace(/\/sub$/, ''), report: null }; },
    close_repo: () => null, take_pending_open: () => [], take_damaged_settings: () => [], recent_problems: () => 'frozen for 900 ms\n', about: () => ({ version: '0.1.0', system: 'Windows 11 24H2 (26100), Git 2.56.1' }),
    repo_status: () => ({ head_oid: oid(1), branch: 'main', upstream: 'origin/main', ahead: 1, behind: 0, entries: state.entries }),
    repo_graph: () => ({
      head_branch: 'main', head_oid: oid(1), edges: [{ from_oid: oid(1), to_oid: oid(2), from_lane: 0, to_lane: 0, lane: 0 }],
      rows: [row(1, { refs: [{ name: 'main', kind: 'branch' }, { name: 'origin/main', kind: 'remote' }] }), row(2, { refs: [{ name: 'feat/search', kind: 'branch' }] }), row(3)],
    }),
    repo_files: async args => ({ status: await handlers.repo_status(args), conflicts: state.conflicts }),
    repo_overview: async args => ({
      status: await handlers.repo_status(args), branches: parts.branches(args), conflicts: state.conflicts,
      rebase: parts.rebase(args), cherry_pick: parts.cherryPick(args), complete: true,
    }),
    repo_lists: args => ({
      remotes: parts.remotes(args), remote_branches: parts.remoteBranches(args), tags: parts.tags(args),
      stashes: handlers.repo_stash_list(args), worktrees: parts.worktrees(args), complete: true,
    }),
    repo_stash_list: () => [{ index: 'stash@{0}', oid: oid(50), subject: 'On main: half done' }],
    repo_submodules: () => [],
    commit_message: ({ oid: id }) => 'Message of ' + Number.parseInt(id, 16) + '\n\nBody',
    commit_details: async args => ({ message: await handlers.commit_message(args), files: parts.commitFiles(args) }),
    repo_to_merge: () => ({ NotAsText: 'NoConflict' }), repo_stopped: () => null, repo_stopped_continue: () => done, repo_stopped_loses: () => ({ files: [], commits: [], not_kept: [], seen: '' }), repo_stopped_skip: () => done, repo_stopped_abort: () => done, repo_kept: () => [], repo_kept_delete: () => null, repo_kept_bring_back: () => ({ branch: null, renamed: [] }),
    stage_files: ({ paths }) => { state.entries = state.entries.map(entry => paths.includes(entry.Untracked?.path) ? { Modified: { path: entry.Untracked.path, xy: 'A.' } } : entry); },
    unstage_files: () => null, discard_files: () => null, commit: () => { state.entries = []; },
    checkout_branch: () => done, fetch_remote: () => done, fetch_in_background: () => ({ ran: true, has_news: true }), repo_stash_pop: () => done, delete_branch: () => null, delete_remote_branch: () => done, commits_only_on: () => 0,
    pull_targets: ({ profile }) => ({ host: hostOf(profile), provider: 'github', targets: [{ repo: { owner: 'o', name: 'r' }, default_branch: 'main', branches: ['feat/search', 'fix/bug', 'main'], remote: 'origin' }] }),
    pull_commits: () => ({ total: 1, commits: [{ subject: 'Add search', body: 'Across files' }] }), push_repo: () => done, repo_merge: () => done,
    repo_pulls: () => [], repo_issues: () => [],
    repo_reflog: () => [{ oid: oid(1), selector: 'HEAD@{0}', subject: 'commit', date: '' }],
    jira_token_status: () => false, trello_token_status: () => false, github_token_status: () => false, gitlab_token_status: () => false, codeberg_token_status: () => false,
    integrations_status: () => ({ provider: null, repo: null, has_token: false, host: null }),
    clone_dir: () => '/src', cancel_clone: () => null, add_favorite: () => null, remove_favorite: () => null, remove_recent: () => null,
    prompt_pending: () => [], rebase_todo_pending: () => [], editor_pending: () => [],
    set_ui_settings: ({ ui }) => ui, pick_folder: () => null,
    terminals_at_work: () => false,
    interface_state: () => ({ running: 'web', chosen: 'web', installed: false, paused: false, failure: null, offer: false }),
  };
  const invoke = vi.fn(async (command: string, args: Args = {}) => {
    if (!handlers[command]) { state.unexpected.push(command); throw 'unexpected command ' + command; }
    // As the real one. Only the tabs are saved for whichever profile they are of.
    const of = args.profile ?? args.host?.profile ?? args.account?.profile;
    if (of !== undefined && of !== state.profiles.active && command !== 'set_session') throw OTHER_PROFILE;
    return structuredClone(await handlers[command](args));
  });
  const backend: Backend = {
    invoke: invoke as Backend['invoke'],
    listen: async (event, handler) => {
      (events[event] ??= []).push(handler as (payload: any) => void);
      return () => { events[event] = events[event].filter(other => other !== handler); };
    },
  };
  return {
    backend, handlers, parts, state,
    emit: (event: string, payload: unknown) => events[event]?.forEach(handler => handler(payload)),
    /** Without the profile that `App` adds. */
    calls: (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args = {}]) => {
      if (!OF_THE_ACTIVE_PROFILE.has(command)) return args;
      const { profile: _, ...own } = args;
      return own;
    }),
    /** The profile each of them was for. */
    profiles: (command: string) => invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args?.profile),
  };
}
