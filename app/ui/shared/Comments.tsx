import type { Discussion } from './hosting';
import { Markdown } from './Markdown';
import type { Shell } from './shell';
import { useUnsent } from './unsent';
import type { AsyncState } from './useAsync';
import './comments.css';

export function CommentList({ id, comments: { data, error }, emptyText, shell, onLink }: {
  id: string; comments: AsyncState<Discussion>; emptyText: string; shell: Shell;
  /** Given for hosts that write comments in Markdown. */
  onLink?: (url: string) => void;
}) {
  return <div id={id}>
    {error !== null && <p className="hint">{error}</p>}
    {data?.has_more && <p className="hint">{data.comments.length ? shell.t('common.moreComments', { n: data.comments.length }) : shell.t('common.olderComments')}</p>}
    {data?.comments.length === 0 && !data.has_more && <p className="hint">{emptyText}</p>}
    {data?.comments.map((comment, at) => <div className="pr-comment" key={comment.id || at}>
      <div className="pr-comment-head hint">{comment.author.login + ' · ' + shell.formatTime(comment.created_at)}</div>
      {onLink ? <Markdown text={comment.body} onLink={onLink} breaks/> : <pre className="pr-comment-body">{comment.body}</pre>}
    </div>)}
  </div>;
}

/** Keeps the text until `onSubmit` resolves true, also in a dialog that is
 * dismissed. Goes once, however often it is pressed; the button is not disabled
 * meanwhile, as that gives the keyboard away. */
export function CommentBox({ rowId, inputId, buttonId, placeholder, label, about, onSubmit }: {
  rowId: string; inputId: string; buttonId: string; placeholder: string; label: string;
  /** Of `unsent.ts`. */
  about: string;
  onSubmit: (body: string) => Promise<boolean>;
}) {
  const { text, sending, write, send } = useUnsent(about);
  return <div id={rowId}>
    <textarea id={inputId} rows={2} placeholder={placeholder} aria-label={placeholder} spellCheck={false} value={text} readOnly={sending}
      onChange={event => write(event.target.value)}/>
    <button id={buttonId} aria-disabled={sending} onClick={() => { if (text.trim()) void send(onSubmit); }}>{label}</button>
  </div>;
}
