import { useRef, useState } from 'react';
import { CommentBox, CommentList } from '../../shared/Comments';
import { isAhead, type Discussion, type Host, type PullRequest, type UserRef } from '../../shared/hosting';
import { Markdown } from '../../shared/Markdown';
import { UNKNOWN_COMMITS } from '../../shared/refusals';
import { openUrl, type Shell } from '../../shared/shell';
import { aboutPull, useUnsent } from '../../shared/unsent';
import { useAsync } from '../../shared/useAsync';
import { PROVIDERS } from '../../shared/providers';

type MergeMethod = 'merge' | 'squash' | 'rebase';
type ReviewEvent = 'approve' | 'request_changes' | 'comment';
type Review = { id: number; author: UserRef; state: string; body: string; submitted_at: string };
type Stack = { parent: PullRequest | null; children: PullRequest[] };

const MERGE_LABELS: Record<MergeMethod, { option: string; sentence: string }> = {
  merge: { option: 'tabs.pulls.mergeCommit', sentence: 'tabs.pulls.mergeLabelMerge' },
  squash: { option: 'tabs.pulls.squash', sentence: 'tabs.pulls.mergeLabelSquash' },
  rebase: { option: 'tabs.pulls.rebase', sentence: 'tabs.pulls.mergeLabelRebase' },
};
// The backend's lowercase wire format has no separator: "changesrequested".
const REVIEW_STATES: Record<string, { badge: string; label: string }> = {
  commented: { badge: 'commented', label: 'tabs.pulls.stateCommented' },
  approved: { badge: 'approved', label: 'tabs.pulls.stateApproved' },
  changesrequested: { badge: 'changes', label: 'tabs.pulls.stateChangesRequested' },
  dismissed: { badge: 'dismissed', label: 'tabs.pulls.stateDismissed' },
  pending: { badge: 'pending', label: 'tabs.pulls.statePending' },
};
const SUBMITTED_STATE: Record<ReviewEvent, string> = {
  approve: 'approved', request_changes: 'changesrequested', comment: 'commented',
};

export type PullDetailProps = {
  shell: Shell;
  host: Host;
  pr: PullRequest;
  revision: number;
  onSelect: (pr: PullRequest) => void;
  onMerged: () => void;
  /** The host said no to a merge or a review, or a merge waits there: somebody
   * has to ask how it is now. */
  onUnsure: () => void;
  /** The host was asked how it is now. */
  onNow: (pr: PullRequest) => void;
};

/** Mounted per PR: drafts, choices and pending requests never carry over. */
export function PullDetail({ shell, host, pr, revision, onSelect, onMerged, onUnsure, onNow }: PullDetailProps) {
  const { t } = shell;
  const keys = PROVIDERS[host.provider];
  const [method, setMethod] = useState<MergeMethod>('merge');
  const [merging, setMerging] = useState(false);
  const detail = useRef<HTMLDivElement>(null);
  const [openedAt] = useState(pr.head_commit);
  const [commentRevision, setCommentRevision] = useState(0);
  const comments = useAsync(() => shell.invoke<Discussion>('repo_pr_comments', { host, number: pr.number }), [revision, commentRevision]);
  const open = pr.state === 'open';
  const methods = (['merge', 'squash', 'rebase'] as const).filter(name => name !== 'rebase' || keys.canRebase);

  /** With the commits the host says are in it, if the list did not say. */
  async function known(): Promise<PullRequest | null> {
    if (pr.head_commit) return pr;
    const now = await shell.invoke<PullRequest>('repo_pr', { host, number: pr.number });
    if (!detail.current) return null; // it is not shown any more
    onNow(now);
    if (now.state !== 'open') return null;
    if (now.head_commit) return now;
    shell.toast(UNKNOWN_COMMITS, true);
    return null;
  }
  async function merge() {
    if (merging) return;
    setMerging(true);
    try {
      const pr = await known();
      if (!pr) return;
      const accepted = await shell.confirm({
        title: t('modal.mergePullRequest'),
        message: t(keys.confirmMerge, { number: pr.number, title: pr.title, label: t(MERGE_LABELS[method].sentence) }),
        confirmLabel: t('tabs.pulls.merge'),
      });
      if (!accepted) return;
      const outcome = await shell.invoke<'merged' | 'queued'>('repo_pr_merge', { host, number: pr.number, method, head: pr.head_commit });
      if (outcome === 'queued') {
        shell.toast(t('toasts.prQueued', { number: pr.number }));
        return onUnsure();
      }
      shell.toast(t('toasts.prMerged', { number: pr.number }));
      // It closes, and the keyboard goes on from the list.
      if (detail.current?.contains(document.activeElement)) detail.current.closest<HTMLElement>('#pulls-panel')?.focus();
      onMerged();
    } catch (error) {
      shell.toast(String(error), true);
      onUnsure();
    } finally {
      setMerging(false);
    }
  }
  async function comment(body: string) {
    try {
      await shell.invoke('repo_pr_comment', { host, number: pr.number, body });
    } catch (error) {
      shell.toast(String(error), true);
      return false;
    }
    setCommentRevision(current => current + 1);
    return true;
  }

  return <div id="pr-detail" ref={detail}>
    <div id="pr-detail-head">
      <span className="pulls-badge">#{pr.number}</span>
      <strong>{pr.title}</strong>
      <span className="hint">{`${pr.source_branch} → ${pr.target_branch} · ${t('tabs.pulls.by', { author: pr.author.login })}`}</span>
    </div>
    <div id="pr-detail-actions">
      {open && <>
        <select id="pr-merge-method" title={t('tabs.pulls.mergeStrategy')} value={method} onChange={event => setMethod(event.target.value as MergeMethod)}>
          {methods.map(name => <option value={name} key={name}>{t(MERGE_LABELS[name].option)}</option>)}
        </select>
        <button id="btn-pr-merge" title={t(keys.mergeTitle)} aria-disabled={merging} onClick={() => void merge()}>{t('tabs.pulls.merge')}</button>
      </>}
      <button id="btn-pr-open" title={t('tabs.pulls.openTitle')} onClick={() => openUrl(shell, pr.url)}>{t(keys.openOn)}</button>
    </div>
    {open && isAhead(pr, openedAt) && <p id="pr-new-commits" className="hint" role="status">{t('tabs.pulls.newCommits')}</p>}
    {pr.body.trim() && <div id="pr-description"><Markdown text={pr.body} onLink={url => openUrl(shell, url)} breaks/></div>}
    {open && keys.hasStacks && <StackSection {...{ shell, host, pr, revision, onSelect }}/>}
    {open && keys.hasReviews && <ReviewSection {...{ shell, host, pr, revision, onUnsure, onNow }}/>}
    <CommentList id="pr-comments" comments={comments} emptyText={t('tabs.pulls.noComments')} shell={shell} onLink={url => openUrl(shell, url)}/>
    <CommentBox rowId="pr-comment-row" inputId="pr-comment-input" buttonId="btn-pr-comment" about={aboutPull(host, pr.number)}
      placeholder={t('tabs.pulls.commentPlaceholder')} label={t('tabs.pulls.comment')} onSubmit={comment}/>
  </div>;
}

type SectionProps = { shell: Shell; host: Host; pr: PullRequest; revision: number };

function StackSection({ shell, host, pr, revision, onSelect }: SectionProps & { onSelect: (pr: PullRequest) => void }) {
  const { t } = shell;
  const { data: stack, error } = useAsync(() => shell.invoke<Stack>('repo_pr_stack', { host, number: pr.number }), [revision]);
  const group = (label: string, prs: PullRequest[]) => prs.length > 0 && <>
    <p className="hint pr-stack-label">{t(label)}</p>
    {prs.map(item => <div className="pr-stack-row" key={item.number} onClick={() => onSelect(item)}>
      <span className="pulls-badge">#{item.number}</span>
      <span className="pulls-title">{item.title}</span>
      {item.state === 'merged' && <span className="pulls-badge merged">{t('tabs.pulls.badgeMerged')}</span>}
      {item.state === 'closed' && <span className="pulls-badge closed">{t('tabs.pulls.badgeClosed')}</span>}
    </div>)}
  </>;
  return <div id="pr-stack-section">
    <h4>{t('tabs.pulls.stack')}</h4>
    <div id="pr-stack">
      {error !== null && <p className="hint">{error}</p>}
      {stack && group('tabs.pulls.stackBase', stack.parent ? [stack.parent] : [])}
      {stack && group('tabs.pulls.stackTop', stack.children)}
      {stack && !stack.parent && !stack.children.length && <p className="hint">{t('tabs.pulls.stackNone')}</p>}
    </div>
  </div>;
}

function ReviewSection({ shell, host, pr, revision, onUnsure, onNow }: SectionProps & Pick<PullDetailProps, 'onUnsure' | 'onNow'>) {
  const { t } = shell;
  const [submitted, setSubmitted] = useState(0);
  const { text: draft, sending, write, send } = useUnsent(aboutPull(host, pr.number) + '\0review');
  const { data: reviews, error } = useAsync(() => shell.invoke<Review[]>('repo_pr_reviews', { host, number: pr.number }), [revision, submitted]);

  /** The host takes a review of commits that are not the newest any more. */
  async function lookAfter(head: string | null) {
    let now: PullRequest;
    // The review is there. How the rest is now can wait for the next list.
    try { now = await shell.invoke<PullRequest>('repo_pr', { host, number: pr.number }); } catch { return; }
    if (isAhead(now, head)) shell.toast(t('toasts.reviewOutdated'));
    onNow(now);
  }
  const submit = (event: ReviewEvent) => send(async body => {
    try {
      await shell.invoke('repo_pr_review', { host, number: pr.number, reviewState: event, body, head: pr.head_commit });
      setSubmitted(current => current + 1);
      shell.toast(t('toasts.reviewSubmitted', { state: t(REVIEW_STATES[SUBMITTED_STATE[event]].label) }));
      void lookAfter(pr.head_commit);
    } catch (failure) {
      shell.toast(String(failure), true);
      onUnsure();
      return false;
    }
    return true;
  });

  return <div id="pr-review-section">
    <h4>{t('tabs.pulls.reviews')}</h4>
    <div id="pr-reviews">
      {error !== null && <p className="hint">{error}</p>}
      {reviews?.length === 0 && <p className="hint">{t('tabs.pulls.noReviews')}</p>}
      {reviews?.map(review => {
        const state = REVIEW_STATES[review.state] ?? REVIEW_STATES.commented;
        return <div className="pr-review" key={review.id}>
          <div className="pr-review-head">
            <span className={'review-badge ' + state.badge}>{t(state.label)}</span>
            {/* Pending reviews have no submission time yet. */}
            <span className="hint">{review.author.login + (review.submitted_at ? ' · ' + shell.formatTime(review.submitted_at) : '')}</span>
          </div>
          {review.body && <Markdown text={review.body} onLink={url => openUrl(shell, url)} breaks/>}
        </div>;
      })}
    </div>
    {/* Reviews that cannot be read (e.g. token scope) cannot be written either. */}
    {/* A button that is disabled gives the keyboard away. */}
    {error === null && <div id="pr-review-row">
      <textarea id="pr-review-input" rows={2} placeholder={t('tabs.pulls.reviewPlaceholder')} aria-label={t('tabs.pulls.reviewPlaceholder')}
        spellCheck={false} value={draft} readOnly={sending} onChange={event => write(event.target.value)}/>
      <button id="btn-review-approve" title={t('tabs.pulls.reviewApproveTitle')} aria-disabled={sending} onClick={() => void submit('approve')}>{t('tabs.pulls.reviewApprove')}</button>
      <button id="btn-review-changes" title={t('tabs.pulls.reviewChangesNeedBody')} aria-disabled={sending || !draft.trim()} onClick={() => { if (draft.trim()) void submit('request_changes'); }}>{t('tabs.pulls.reviewRequestChanges')}</button>
      <button id="btn-review-comment" title={t('tabs.pulls.reviewCommentTitle')} aria-disabled={sending} onClick={() => void submit('comment')}>{t('tabs.pulls.reviewComment')}</button>
    </div>}
  </div>;
}
