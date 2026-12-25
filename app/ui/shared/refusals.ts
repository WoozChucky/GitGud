import type { Translate } from './shell';

/** What the backend says when a command was meant for a profile or an account
 * that is no longer the one in use. As in crates/gud-app/src/account.rs. */
export const OTHER_PROFILE = 'nothing was done: another profile is active now';
export const OTHER_ACCOUNT = 'nothing was done: this account is not connected any more';

/** Commands that use the name, the logins or the lists of a profile without
 * saying which one in their own arguments. `App` tells them which one shows, and
 * does not send them while that changes. */
export const OF_THE_ACTIVE_PROFILE: ReadonlySet<string> = new Set([
  'fetch_remote', 'pull_repo', 'push_repo', 'repo_push_head_to', 'repo_push_tags', 'delete_remote_branch', 'fetch_in_background',
  'repo_submodule_update', 'commit', 'repo_tag_create', 'repo_revert', 'repo_merge', 'repo_rebase_start', 'repo_rebase_onto', 'repo_rebase_continue',
  'repo_cherry_pick', 'repo_cherry_pick_continue', 'repo_stash_push',
  // Files that are written out may have to be downloaded first, such as those of Git LFS.
  'checkout_branch', 'repo_reset', 'repo_worktree_add', 'repo_stash_apply', 'repo_stash_pop', 'repo_rebase_abort', 'repo_cherry_pick_abort', 'discard_files',
  'apply_patch', 'repo_resolve_conflict', 'repo_stopped_continue', 'repo_stopped_skip', 'repo_stopped_abort', 'repo_kept_bring_back',
  'clone_repo', 'open_repo', 'add_favorite', 'remove_favorite', 'reorder_favorites', 'remove_recent',
]);

/** The same when a pull request is not what the user has seen any more. */
export const NEW_COMMITS = 'nothing was merged: there are new commits';
/** Or when nobody can say whether it is. */
export const UNKNOWN_COMMITS = 'nothing was merged: the host does not say which commits are in it';

const WORDS: Record<string, string> = {
  [OTHER_PROFILE]: 'toasts.otherProfile', [OTHER_ACCOUNT]: 'toasts.otherAccount', [NEW_COMMITS]: 'toasts.newCommits',
  [UNKNOWN_COMMITS]: 'toasts.unknownCommits',
};

/** The same in the user's language; every other error as it is. */
export const inWords = (error: unknown, t: Translate): unknown =>
  typeof error === 'string' && Object.hasOwn(WORDS, error) ? t(WORDS[error]) : error;
