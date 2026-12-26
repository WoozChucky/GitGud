import type { Translate } from './shell';

/** What the backend says when it refused something the user can put right. As in
 * crates/gud-app/src/account.rs and crates/gud-http/src/address.rs. */
export const OTHER_PROFILE = 'nothing was done: another profile is active now';
export const OTHER_ACCOUNT = 'nothing was done: this account is not connected any more';
export const OTHER_SERVER = 'nothing was saved: this token is for another server than the one in the settings';
export const KEY_FOR_OTHER_SERVER = 'nothing was saved: the stored key is for the server this provider had before';
export const AI_NAME_TAKEN = 'nothing was saved: another AI provider has this name, apart from capital letters';
export const AI_SHARED_KEY = 'nothing was sent: two AI providers have the same name apart from capital letters, and share one key';
export const ADDRESS_WITH_LOGIN = 'nothing was saved: this address has a login in it (what stands before the @)';

/** Commands that use the name, the logins or the lists of a profile without
 * saying which one in their own arguments. `App` tells them which one shows, and
 * does not send them while that changes. */
export const OF_THE_ACTIVE_PROFILE: ReadonlySet<string> = new Set([
  'fetch_remote', 'pull_repo', 'push_repo', 'repo_push_head_to', 'repo_push_tags', 'delete_remote_branch', 'fetch_in_background',
  'repo_submodule_update', 'commit', 'repo_tag_create', 'repo_revert', 'repo_merge', 'repo_rebase_start', 'repo_rebase_onto',
  'repo_cherry_pick', 'repo_stash_push',
  // Files that are written out may have to be downloaded first, such as those of Git LFS.
  'checkout_branch', 'repo_reset', 'repo_worktree_add', 'repo_stash_apply', 'repo_stash_pop', 'discard_files',
  'apply_patch', 'repo_resolve_conflict', 'repo_stopped_continue', 'repo_stopped_skip', 'repo_stopped_abort', 'repo_kept_bring_back',
  'clone_repo', 'open_repo', 'add_favorite', 'remove_favorite', 'reorder_favorites', 'remove_recent',
]);

/** The same when a pull request is not what the user has seen any more. */
export const NEW_COMMITS = 'nothing was merged: there are new commits';
/** Or when nobody can say whether it is. */
export const UNKNOWN_COMMITS = 'nothing was merged: the host does not say which commits are in it';

/** A file is not in the conflict that was being solved any more. */
export const OTHER_CONFLICT = 'nothing was written: this file is in another conflict now, or in none';

const WORDS: Record<string, string> = {
  [OTHER_PROFILE]: 'toasts.otherProfile', [OTHER_ACCOUNT]: 'toasts.otherAccount', [NEW_COMMITS]: 'toasts.newCommits',
  [UNKNOWN_COMMITS]: 'toasts.unknownCommits', [OTHER_CONFLICT]: 'toasts.otherConflict', [OTHER_SERVER]: 'toasts.otherServer', [ADDRESS_WITH_LOGIN]: 'toasts.addressWithLogin',
  [KEY_FOR_OTHER_SERVER]: 'settings.aiForm.keyOtherServer', [AI_NAME_TAKEN]: 'settings.aiForm.nameCase', [AI_SHARED_KEY]: 'settings.aiForm.sharedKey',
};

/** The same in the user's language; every other error as it is. */
export const inWords = (error: unknown, t: Translate): unknown =>
  typeof error === 'string' && Object.hasOwn(WORDS, error) ? t(WORDS[error]) : error;
