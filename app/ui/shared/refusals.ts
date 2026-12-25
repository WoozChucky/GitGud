import type { Translate } from './shell';

/** What the backend says when a command was meant for a profile or an account
 * that is no longer the one in use. As in crates/gud-app/src/account.rs. */
export const OTHER_PROFILE = 'nothing was done: another profile is active now';
export const OTHER_ACCOUNT = 'nothing was done: this account is not connected any more';

/** Commands that use the logins or change the lists of whatever profile is
 * active: they do not say which one they mean, so they must not be sent while
 * that changes. */
export const OF_THE_ACTIVE_PROFILE: ReadonlySet<string> = new Set([
  'fetch_remote', 'pull_repo', 'push_repo', 'repo_push_head_to', 'repo_push_tags', 'delete_remote_branch', 'fetch_in_background',
  'clone_repo', 'open_repo', 'add_favorite', 'remove_favorite', 'reorder_favorites', 'remove_recent',
]);

/** The same in the user's language; every other error as it is. */
export const inWords = (error: unknown, t: Translate): unknown =>
  error === OTHER_PROFILE ? t('toasts.otherProfile') : error === OTHER_ACCOUNT ? t('toasts.otherAccount') : error;
