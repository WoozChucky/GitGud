import { useEffect, useRef, useState, type RefObject } from 'react';
import { copyText } from '../../app/clipboard';
import { Modal } from '../../shared/Modal';
import type { Translate } from '../../shared/shell';
import { PromptLayer } from './PromptLayer';
import { useSessionQueue, type GitPromptBridge } from './useSessionQueue';
import './git-prompts.css';

export type CredentialRequest = { session_id: string; kind: string; url_or_key: string | null };
export type TodoLine = { action: string; commit: string | null; subject: string; editable: boolean; raw: string };
export type TodoRequest = { session_id: string; lines: TodoLine[] };
export type MessageRequest = { session_id: string; content: string };

const TODO_ACTIONS = ['pick', 'reword', 'edit', 'squash', 'fixup', 'drop'];
const CREDENTIAL_TITLES: Record<string, string> = {
  u: 'prompts.usernameRequired',
  pw: 'prompts.passwordRequired',
  p: 'prompts.passphraseRequired',
};

/** Dialogs opened by git itself (askpass, sequence editor, message editor). A
 * git process blocks on each, so the credential prompt stacks on top. */
export function GitPrompts({ bridge, t }: { bridge: GitPromptBridge; t: Translate }) {
  const onGone = () => bridge.onError(t('prompts.gone'));
  const todos = useSessionQueue<TodoRequest>(bridge, 'gud://rebase-todo', 'rebase_todo_pending', onGone);
  /** What was typed into the visible message, if anything. */
  const typed = useRef<string | null>(null);
  /** Messages git no longer waited for when they were written. */
  const [unsent, setUnsent] = useState<string[]>([]);
  const messages = useSessionQueue<MessageRequest>(bridge, 'gud://editor-message', 'editor_pending', () => {
    onGone();
    const text = typed.current;
    if (text !== null) setUnsent(current => [...current, text]);
  });
  const credentials = useSessionQueue<CredentialRequest>(bridge, 'gud://prompt', 'prompt_pending', onGone);
  const [remember, setRemember] = useState(true);
  const top = credentials.current ? 'credential' + credentials.current.revision
    : messages.current ? 'message' + messages.current.revision
    : todos.current ? 'todo' + todos.current.revision
    : unsent.length ? 'unsent' + unsent.length : null;

  return <PromptLayer top={top}>
    {unsent.length > 0 && <UnsentMessage key={'unsent' + unsent.length} text={unsent[0]} t={t} onClose={() => setUnsent(current => current.slice(1))}/>}
    {todos.current && <RebaseTodoEditor key={'todo' + todos.current.revision} lines={todos.current.item.lines} busy={todos.busy} t={t}
      onApply={(order, actions) => void todos.settle('rebase_todo_apply', { order, actions })}
      onCancel={() => void todos.settle('rebase_todo_cancel')}/>}
    {messages.current && <MessageEditor key={'message' + messages.current.revision} content={messages.current.item.content} busy={messages.busy} typed={typed} t={t}
      onApply={content => void messages.settle('editor_apply', { content })}
      onCancel={() => { typed.current = null; void messages.settle('editor_cancel'); }}/>}
    {credentials.current && <CredentialPrompt key={'credential' + credentials.current.revision} request={credentials.current.item} busy={credentials.busy} t={t}
      remember={remember} onRemember={setRemember}
      onAnswer={(value, remember) => void credentials.settle('prompt_answer', { value, remember })}
      onCancel={() => void credentials.settle('prompt_cancel')}/>}
  </PromptLayer>;
}

function CredentialPrompt(props: {
  request: CredentialRequest; busy: boolean; t: Translate; remember: boolean;
  onRemember: (remember: boolean) => void; onAnswer: (value: string, remember: boolean) => void; onCancel: () => void;
}) {
  const { request, busy, t } = props;
  const [value, setValue] = useState('');
  const title = t(CREDENTIAL_TITLES[request.kind] ?? 'prompts.credentialRequired');
  // Without an address or a key there is nothing to find it again by.
  const target = request.url_or_key;
  const answer = () => props.onAnswer(value, !!target && props.remember);
  return <Modal overlayId="prompt-overlay" cardId="prompt-modal" label={title} onEscape={props.onCancel}>
    <h3 id="prompt-title">{title}</h3>
    <p id="prompt-target" className="hint">{target ? t('prompts.forTarget', { target }) : ''}</p>
    <input id="prompt-input" type={request.kind === 'u' ? 'text' : 'password'} autoComplete="off" spellCheck={false} data-autofocus
      aria-label={title} value={value} onChange={event => setValue(event.target.value)}
      onKeyDown={event => { if (event.key === 'Enter') answer(); }}/>
    {target && <label id="prompt-remember-label">
      <input type="checkbox" id="prompt-remember" checked={props.remember} onChange={event => props.onRemember(event.target.checked)}/>
      <span>{t('prompts.remember')}</span>
    </label>}
    <div id="prompt-actions">
      <button id="prompt-cancel" disabled={busy} onClick={props.onCancel}>{t('common.cancel')}</button>
      <button id="prompt-answer" disabled={busy} onClick={answer}>{t('prompts.answer')}</button>
    </div>
  </Modal>;
}

function RebaseTodoEditor(props: {
  lines: TodoLine[]; busy: boolean; t: Translate;
  /** `order[i]` = original index for output row i; '' keeps a static line's word. */
  onApply: (order: number[], actions: string[]) => void; onCancel: () => void;
}) {
  const { t } = props;
  const [rows, setRows] = useState(() => props.lines.map((line, index) => ({ line, index, action: line.action })));
  function move(from: number, to: number) {
    setRows(current => {
      const next = [...current];
      [next[from], next[to]] = [next[to], next[from]];
      return next;
    });
  }
  return <Modal overlayId="rebase-overlay" cardId="rebase-modal" label={t('rebaseModal.title')}>
    <h3>{t('rebaseModal.title')}</h3>
    <p className="hint">{t('rebaseModal.hint')}</p>
    <div id="rebase-todo-list">
      {rows.map(({ line, index, action }, position) => line.editable
        ? <div className="todo-row" key={index}>
          <button className="todo-move" aria-label={t('settings.tools.moveUp')} disabled={position === 0} onClick={() => move(position, position - 1)}>↑</button>
          <button className="todo-move" aria-label={t('settings.tools.moveDown')} disabled={position === rows.length - 1} onClick={() => move(position, position + 1)}>↓</button>
          <select className="todo-action" value={action} onChange={event => {
            const value = event.target.value;
            setRows(current => current.map(row => row.index === index ? { ...row, action: value } : row));
          }}>{TODO_ACTIONS.map(name => <option value={name} key={name}>{name}</option>)}</select>
          <span className="todo-desc">{(line.commit ? line.commit + ' ' : '') + line.subject}</span>
        </div>
        : <div className="todo-row todo-static" key={index}><span className="todo-desc">{line.raw}</span></div>)}
    </div>
    <div id="rebase-actions">
      <button id="rebase-cancel" disabled={props.busy} onClick={props.onCancel}>{t('common.cancel')}</button>
      <button id="rebase-apply" disabled={props.busy}
        onClick={() => props.onApply(rows.map(row => row.index), rows.map(row => row.line.editable ? row.action : ''))}>{t('common.apply')}</button>
    </div>
  </Modal>;
}

function MessageEditor(props: {
  content: string; busy: boolean; t: Translate; typed: RefObject<string | null>;
  onApply: (content: string) => void; onCancel: () => void;
}) {
  const { t } = props;
  // Round-trips verbatim: whatever is submitted becomes git's message file.
  const [content, setContent] = useState(props.content);
  useEffect(() => { props.typed.current = null; }, []); // of the message before
  return <Modal overlayId="editor-overlay" cardId="editor-modal" label={t('editorModal.title')} onEscape={props.onCancel}>
    <h3>{t('editorModal.title')}</h3>
    <p className="hint">{t('editorModal.hint')}</p>
    <textarea id="editor-input" rows={10} spellCheck={false} data-autofocus aria-label={t('editorModal.title')} value={content}
      onChange={event => {
        setContent(event.target.value);
        props.typed.current = event.target.value;
      }}
      onKeyDown={event => {
        if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
        event.preventDefault();
        props.onApply(content);
      }}/>
    <div id="editor-actions">
      <button id="editor-cancel" disabled={props.busy} onClick={props.onCancel}>{t('common.cancel')}</button>
      <button id="editor-apply" disabled={props.busy} onClick={() => props.onApply(content)}>{t('common.apply')}</button>
    </div>
  </Modal>;
}

/** Only its button closes it: Escape was meant for the editor before it. */
function UnsentMessage({ text, t, onClose }: { text: string; t: Translate; onClose: () => void }) {
  const [copied, setCopied] = useState(false);
  return <Modal overlayId="unsent-overlay" cardId="unsent-modal" label={t('editorModal.title')}>
    <h3>{t('editorModal.title')}</h3>
    <p className="hint">{t('editorModal.unsent')}</p>
    <textarea id="unsent-text" rows={10} readOnly data-autofocus aria-label={t('editorModal.title')} value={text}/>
    <div id="unsent-actions">
      <button id="unsent-copy" onClick={() => void copyText(text).then(setCopied)}>{t(copied ? 'toasts.copied' : 'menu.copy')}</button>
      <button id="unsent-close" onClick={onClose}>{t('common.close')}</button>
    </div>
  </Modal>;
}
