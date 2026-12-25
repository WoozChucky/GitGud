import type { KeyboardEvent } from 'react';
import { splitMessage, type CommitDraft } from '../../app/drafts';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import './composer.css';

/** What a message describes: the same files the commit button would commit. */
export type CommitScope = 'staged' | 'all' | 'amend';

export type CommitComposerProps = {
  t: Translate;
  draft: CommitDraft;
  staged: number;
  unstaged: number;
  /** Name of the AI provider in use; null when none is set up. */
  ai: string | null;
  writing: boolean;
  /** The commit ends a merge. That can have taken everything from ours, and other
   * changes are no part of it. */
  merging: boolean;
  /** A commit is under way, which may outlive this box. */
  committing: boolean;
  canUndo: boolean;
  onDraft: (change: Partial<CommitDraft>) => void;
  /** Stages everything first when the button says so. */
  onCommit: () => void;
  onWrite: (scope: CommitScope) => void;
  onStopWriting: () => void;
  onUndoWriting: () => void;
  onSetUpAi: () => void;
  /** Message of the commit that amending replaces. */
  onLoadHead: () => Promise<string | null>;
};

export function CommitComposer(props: CommitComposerProps) {
  const { t, draft, staged, unstaged, ai, writing, committing, merging, onDraft } = props;
  const hasMessage = draft.summary.trim() !== '';
  // Amending may change only the message.
  const stageFirst = !staged && unstaged > 0 && !draft.amend && !merging;
  const something = staged > 0 || stageFirst || draft.amend;
  const ready = hasMessage && (something || merging) && !committing;

  async function toggleAmend(amend: boolean) {
    onDraft({ amend });
    if (!amend || hasMessage || draft.description.trim()) return;
    const message = await props.onLoadHead();
    if (message !== null) onDraft(splitMessage(message));
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
    event.preventDefault();
    if (ready) props.onCommit();
  }
  const label = draft.amend ? t('tabs.changes.commitAmend')
    : stageFirst ? t('tabs.changes.stageAndCommit', { n: unstaged })
    : staged ? t('tabs.changes.commitFiles', { n: staged }) : t('tabs.changes.commit');

  return <div id="commit-box">
    <div id="commit-head">
      <span>{t('tabs.changes.commitMessage')}</span>
      {props.canUndo && !writing && <button className="btn-ghost" title={t('tabs.changes.undoWritingTitle')} onClick={props.onUndoWriting}>{t('tabs.changes.undoWriting')}</button>}
      {ai === null ? <button className="btn-ghost" title={t('tabs.changes.setUpAiTitle')} onClick={props.onSetUpAi}><Icon name="sparkle"/>{t('tabs.changes.setUpAi')}</button>
        : writing ? <button onClick={props.onStopWriting}><span className="spinner"/>{t('tabs.changes.stopWriting')}</button>
        : <button title={t('tabs.changes.writeTitle', { provider: ai })} disabled={committing || !something}
            onClick={() => props.onWrite(draft.amend ? 'amend' : staged ? 'staged' : 'all')}><Icon name="sparkle"/>{t('tabs.changes.write')}</button>}
    </div>
    <div id="commit-summary-row">
      <input id="commit-summary" type="text" spellCheck={false} placeholder={t('tabs.changes.commitPlaceholder')} value={draft.summary}
        onChange={event => onDraft({ summary: event.target.value })} onKeyDown={onKeyDown}/>
      <span id="commit-counter" className={draft.summary.length > 72 ? 'over' : ''} title={t('tabs.changes.lengthHint')}>{draft.summary.length || ''}</span>
    </div>
    <textarea id="commit-description" rows={3} placeholder={t('tabs.changes.descPlaceholder')} value={draft.description}
      onChange={event => onDraft({ description: event.target.value })} onKeyDown={onKeyDown}/>
    <div id="commit-options">
      <label><input type="checkbox" checked={draft.amend} onChange={event => void toggleAmend(event.target.checked)}/>{t('tabs.changes.amend')}</label>
      <label><input type="checkbox" checked={draft.signOff} onChange={event => onDraft({ signOff: event.target.checked })}/>{t('tabs.changes.signoff')}</label>
    </div>
    <button id="btn-commit" className="btn-success" disabled={!ready} title="Ctrl+Enter" onClick={props.onCommit}>{label}</button>
  </div>;
}
