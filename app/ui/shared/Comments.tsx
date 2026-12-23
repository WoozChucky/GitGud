import { useState } from 'react';
import type { Comment } from './hosting';
import { Markdown } from './Markdown';
import type { Shell } from './shell';
import type { AsyncState } from './useAsync';
import './comments.css';

export function CommentList({ id, comments, emptyText, shell, onLink }: {
  id: string; comments: AsyncState<Comment[]>; emptyText: string; shell: Shell;
  /** Given for hosts that write comments in Markdown. */
  onLink?: (url: string) => void;
}) {
  return <div id={id}>
    {comments.error !== null && <p className="hint">{comments.error}</p>}
    {comments.data?.length === 0 && <p className="hint">{emptyText}</p>}
    {comments.data?.map(comment => <div className="pr-comment" key={comment.id}>
      <div className="pr-comment-head hint">{comment.author.login + ' · ' + shell.formatTime(comment.created_at)}</div>
      {onLink ? <Markdown text={comment.body} onLink={onLink} breaks/> : <pre className="pr-comment-body">{comment.body}</pre>}
    </div>)}
  </div>;
}

/** Unsent text by `draftKey`, for boxes in dialogs that are easily dismissed. */
const drafts = new Map<string, string>();

/** Keeps the draft until `onSubmit` resolves true; disabled while sending, so a
 * double click cannot post twice. */
export function CommentBox({ rowId, inputId, buttonId, placeholder, label, draftKey, onSubmit }: {
  rowId: string; inputId: string; buttonId: string; placeholder: string; label: string;
  draftKey?: string;
  onSubmit: (body: string) => Promise<boolean>;
}) {
  const [draft, setText] = useState(() => (draftKey && drafts.get(draftKey)) || '');
  const setDraft = (text: string) => {
    setText(text);
    if (draftKey) drafts.set(draftKey, text);
  };
  const [sending, setSending] = useState(false);
  async function submit() {
    const body = draft.trim();
    if (!body || sending) return;
    setSending(true);
    const sent = await onSubmit(body);
    setSending(false);
    if (sent) setDraft('');
  }
  return <div id={rowId}>
    <textarea id={inputId} rows={2} placeholder={placeholder} aria-label={placeholder} spellCheck={false} value={draft} readOnly={sending}
      onChange={event => setDraft(event.target.value)}/>
    <button id={buttonId} disabled={sending} onClick={() => void submit()}>{label}</button>
  </div>;
}
