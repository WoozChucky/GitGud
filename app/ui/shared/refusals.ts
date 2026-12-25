import type { Translate } from './shell';

/** What the backend says when a command was meant for a profile or an account
 * that is no longer the one in use. As in crates/gud-app/src/account.rs. */
export const OTHER_PROFILE = 'nothing was done: another profile is active now';
export const OTHER_ACCOUNT = 'nothing was done: this account is not connected any more';

/** The same in the user's language; every other error as it is. */
export const inWords = (error: unknown, t: Translate): unknown =>
  error === OTHER_PROFILE ? t('toasts.otherProfile') : error === OTHER_ACCOUNT ? t('toasts.otherAccount') : error;
