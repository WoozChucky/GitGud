import type { Translate } from '../shared/shell';
import { joinMessage, splitMessage, type CommitDraft } from './drafts';
import type { BroughtBack, Losses, Stopped } from './types';

// What is said about a merge, revert, cherry-pick or rebase that waits, how it
// goes on, and what to ask before it ends. The rules for the native interface
// are in crates/gud-ui-core/src/stopped.rs and are the same.

export type Files = { staged: number; conflicted: number };
export type How = 'abort' | 'skip';

const short = (oid: string | null) => oid?.slice(0, 7) ?? '';

export function stoppedTitle({ kind, oid, theirs }: Stopped, t: Translate): string {
  if (kind === 'rebase') return t('tabs.branches.rebasing', { branch: theirs.branch ?? '' });
  if (kind === 'merge') return t('merge.stopped.merging', { name: theirs.branch ?? short(oid) });
  if (kind === 'revert') return oid ? t('merge.stopped.reverting', { oid: short(oid) }) : t('merge.stopped.revertingMore');
  return oid ? t('tabs.changes.cherryPicking', { oid: short(oid) }) : t('merge.stopped.pickingMore');
}

/** Git makes no empty commit of a revert or cherry-pick, and waits until it is
 * left out. A merge that took everything from ours is a commit all the same. */
export const isEmpty = ({ kind, oid }: Stopped, { staged, conflicted }: Files): boolean =>
  (kind === 'revert' || kind === 'cherry_pick') && oid !== null && !staged && !conflicted;

export function stoppedHint(stopped: Stopped, files: Files, t: Translate): string {
  if (files.conflicted) return t('tabs.changes.conflictsLeft', { n: files.conflicted });
  if (isEmpty(stopped, files)) return t('merge.stopped.empty');
  return t(stopped.oid === null && stopped.kind !== 'rebase' ? 'merge.stopped.more' : 'tabs.changes.readyToContinue');
}

/** The message for the box: what Git has prepared. A rebase has its own way to
 * ask for messages. */
export const preparedMessage = (stopped: Stopped | null): string | null =>
  stopped && stopped.kind !== 'rebase' && stopped.oid !== null && stopped.message.trim() ? stopped.message : null;

/** Going on commits with the message of Git. The one in the box can be another
 * one, which somebody has typed for this or for something else. */
export function askBeforeContinue(stopped: Stopped, draft: CommitDraft, t: Translate) {
  const prepared = preparedMessage(stopped), typed = joinMessage(draft);
  if (prepared === null || !typed || typed === joinMessage(splitMessage(prepared))) return null;
  return { title: t('merge.stopped.otherMessage'), message: t('merge.stopped.otherMessageHint', { message: splitMessage(prepared).summary }), confirmLabel: t('common.continue') };
}

/** More would push the buttons of the question out of the window. */
const NAMED = 8;
const list = (names: string[]) => (names.length > NAMED + 1 ? [...names.slice(0, NAMED), `… (+${names.length - NAMED})`] : names).join('\n');

const ABORT = { merge: 'merge.stopped.abortMerge', revert: 'merge.stopped.abortRevert', cherry_pick: 'merge.stopped.abortPick', rebase: 'merge.stopped.abortRebase' };

/** With what goes with it, and which of that is in no copy. */
export function askBeforeEnd(kind: Stopped['kind'], how: How, { files, commits, not_kept: notKept }: Losses, t: Translate) {
  const kept = files.filter(file => !notKept.some(not => not.path === file.path));
  const without = (why: string) => notKept.filter(not => not.why === why).map(not => not.path);
  const said: Array<[string, string[]]> = [
    ['merge.stopped.kept', [...commits.map(({ oid, subject }) => `${short(oid)} ${subject ?? ''}`), ...kept.filter(file => file.work !== 'in_the_way').map(file => file.path)]],
    ['merge.stopped.ignored', kept.filter(file => file.work === 'in_the_way').map(file => file.path)],
    ['merge.stopped.tooLarge', without('too_large')], ['merge.stopped.repository', without('repository')], ['merge.stopped.name', without('name')],
  ];
  const lines = said.filter(([, names]) => names.length).map(([key, names]) => t(key, { files: list(names) }));
  return how === 'abort'
    ? { title: t(ABORT[kind]), message: [t('merge.stopped.abortHint'), ...lines].join('\n\n'), confirmLabel: t('common.abort'), danger: true }
    : { title: t('merge.stopped.skipAsk'), message: [t('merge.stopped.skipHint'), ...lines].join('\n\n'), confirmLabel: t('merge.stopped.skip') };
}

/** Where a copy is after it was brought back. */
export function broughtBack({ folder, branch, renamed }: BroughtBack, t: Translate): string {
  const lines = [t('notices.broughtBack', { folder })];
  if (branch !== null) lines.push(t('notices.broughtBackBranch', { branch }));
  if (renamed.length) lines.push(t('notices.broughtBackRenamed', { files: list(renamed.map(({ path, to }) => `${path} → ${to}`)) }));
  return lines.join('\n');
}

export const losesNothing = ({ files, commits, not_kept: notKept }: Losses) => !files.length && !commits.length && !notKept.length;
