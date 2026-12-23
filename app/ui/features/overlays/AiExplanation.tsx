import { Markdown } from '../../shared/Markdown';
import { Modal } from '../../shared/Modal';
import type { Translate } from '../../shared/shell';
import './ai-explanation.css';

export type AnswerState = { kind: 'waiting' } | { kind: 'answer' | 'error'; text: string };
export type AnswerOptions = {
  title: string;
  /** What the answer is about, such as the commit's subject. */
  subject?: string;
  onCopy: (text: string) => void;
  onLink: (url: string) => void;
};

export function AiExplanation({ options, state, t, onClose }: { options: AnswerOptions; state: AnswerState; t: Translate; onClose: () => void }) {
  const { title, subject, onCopy, onLink } = options;
  return <Modal overlayClass="gg-modal-overlay" cardId="ai-explain-modal" cardClass="gg-modal-card" label={title} onEscape={onClose} onBackdrop={onClose}>
    <header>
      <h3 className="gg-modal-title">{title}</h3>
      {subject && <p id="ai-explain-subject" title={subject}>{subject}</p>}
    </header>
    <div id="ai-explain-text" aria-live="polite" aria-busy={state.kind === 'waiting'} tabIndex={state.kind === 'answer' ? 0 : undefined}>
      {state.kind === 'waiting' ? <p className="hint"><span className="spinner"/>{t('settings.ai.thinking')}</p>
        : state.kind === 'error' ? <p className="gg-form-error" role="alert">{state.text}</p>
        : <Markdown text={state.text} onLink={onLink}/>}
    </div>
    <div className="gg-modal-actions">
      {state.kind === 'answer' && <button onClick={() => onCopy(state.text)}>{t('menu.copy')}</button>}
      <button id="ai-explain-close" data-autofocus onClick={onClose}>{t('common.close')}</button>
    </div>
  </Modal>;
}
