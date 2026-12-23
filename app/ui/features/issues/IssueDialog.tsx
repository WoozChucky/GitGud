import { useState } from 'react';
import { createPortal } from 'react-dom';
import { CommentBox, CommentList } from '../../shared/Comments';
import { Avatar, LabelChip } from '../../shared/HoverCard';
import type { Comment, Issue, UserRef } from '../../shared/hosting';
import { Icon } from '../../shared/Icon';
import { Markdown } from '../../shared/Markdown';
import { Modal } from '../../shared/Modal';
import { PROVIDERS, type Provider } from '../../shared/providers';
import { openUrl, type Shell } from '../../shared/shell';
import { useAsync } from '../../shared/useAsync';
import { issueStatus } from './IssuesPanel';
import '../overlays/dialog.css';

export function IssueDialog({ shell, repoPath, provider, issue, revision, onClose, onCreateBranch }: {
  shell: Shell; repoPath: string; provider: Provider; issue: Issue; revision: number; onClose: () => void; onCreateBranch: () => void;
}) {
  const { t } = shell;
  const [sent, setSent] = useState(0);
  const comments = useAsync(() => shell.invoke<Comment[]>('repo_issue_comments', { path: repoPath, number: issue.number }), [revision, sent]);
  const onLink = (url: string) => openUrl(shell, url);
  async function comment(body: string) {
    try {
      await shell.invoke('repo_issue_comment', { path: repoPath, number: issue.number, body });
    } catch (error) {
      shell.toast(String(error), true);
      return false;
    }
    setSent(current => current + 1);
    return true;
  }
  const person = (user: UserRef) => <span className="issue-person" key={user.login}><Avatar user={user}/>{user.login}</span>;

  return createPortal(<Modal overlayClass="gg-modal-overlay" cardId="issue-dialog" cardClass="gg-modal-card" label={`#${issue.number} ${issue.title}`} onEscape={onClose} onBackdrop={onClose}>
    <div id="issue-head">
      <h3 className="gg-modal-title"><span className="pulls-num">#{issue.number}</span> {issue.title}</h3>
      <button className="icon-btn" title={t('common.close')} aria-label={t('common.close')} onClick={onClose}><Icon name="cross"/></button>
    </div>
    <div id="issue-body" tabIndex={0} data-autofocus>
      <dl id="issue-facts">
        <dt>{t('tooltip.status')}</dt><dd>{issueStatus(issue, shell)}</dd>
        {issue.labels.length > 0 && <><dt>{t('tooltip.labels')}</dt><dd>{issue.labels.map(label => <LabelChip label={label} key={label.name}/>)}</dd></>}
        <dt>{t('tabs.issues.assignees')}</dt><dd>{issue.assignees.length ? issue.assignees.map(person) : t('tooltip.unassigned')}</dd>
        <dt>{t('tabs.issues.reporter')}</dt><dd>{person(issue.author)}<span className="hint">{shell.formatTime(issue.created_at)}</span></dd>
      </dl>
      {issue.body.trim() ? <Markdown text={issue.body} onLink={onLink} breaks/> : <p className="hint">{t('tabs.issues.noDescription')}</p>}
      <h4>{t('tabs.issues.comments')}</h4>
      {comments.loading && !comments.data && <p className="hint">{t('common.loading')}</p>}
      <CommentList id="issue-comments" comments={comments} emptyText={t('tabs.pulls.noComments')} shell={shell} onLink={onLink}/>
      <CommentBox rowId="issue-comment-row" inputId="issue-comment-input" buttonId="btn-issue-comment" draftKey={`${repoPath}#${issue.number}`}
        placeholder={t('tabs.pulls.commentPlaceholder')} label={t('tabs.pulls.comment')} onSubmit={comment}/>
    </div>
    <div className="gg-modal-actions">
      <button id="btn-issue-open" className="btn-ghost" title={t('tabs.pulls.openTitle')} onClick={() => onLink(issue.url)}>{t(PROVIDERS[provider].openOn)}</button>
      <button id="btn-issue-branch" title={t('tabs.issues.createBranchTitle')} onClick={onCreateBranch}>{t('modal.createBranch')}</button>
    </div>
  </Modal>, document.body);
}
