import { Store } from './store';
import { uiState } from './ui-state';

/** `head` is the commit that `amend` replaces. */
export type CommitDraft = { summary: string; description: string; amend: boolean; signOff: boolean; head?: string };
export type Message = Pick<CommitDraft, 'summary' | 'description'>;
export const EMPTY_DRAFT: CommitDraft = { summary: '', description: '', amend: false, signOff: false };

/** Git's convention: first line, blank line, body. */
export function splitMessage(message: string): Message {
  const newline = message.indexOf('\n');
  return newline < 0 ? { summary: message.trim(), description: '' } : { summary: message.slice(0, newline).trim(), description: message.slice(newline + 1).trim() };
}
/** The reverse, as git stores it. */
export const joinMessage = ({ summary, description }: Message): string => [summary.trim(), description.trim()].filter(Boolean).join('\n\n');

export type DraftState = {
  draft: CommitDraft;
  /** The AI request being waited for. */
  writing: symbol | null;
  /** What the user had typed before an AI message took its place. */
  replaced: Message | null;
  /** From the press of the button to the end of the commit. */
  committing: boolean;
  /** The message of Git for the merge, revert or cherry-pick that waits. */
  suggested: string | null;
};
const EMPTY: DraftState = { draft: EMPTY_DRAFT, writing: null, replaced: null, committing: false, suggested: null };

/** Followed by the repository's path. */
const KEY = 'gg.draft.';
function readDraft(saved: unknown): CommitDraft {
  const { summary, description, amend, signOff, head } = (saved ?? {}) as Record<string, unknown>;
  return {
    summary: typeof summary === 'string' ? summary : '', description: typeof description === 'string' ? description : '', signOff: signOff === true,
    amend: amend === true, ...(amend === true && typeof head === 'string' && { head }),
  };
}

/** Unfinished commit messages per repository. They outlive the panel, so
 * switching tabs loses neither the text nor an answer still on its way, and
 * the text outlives GitGud. */
export class Drafts {
  readonly store = new Store<Record<string, DraftState>>(Object.fromEntries(
    uiState.entries(KEY).map(([path, saved]) => [path, { ...EMPTY, draft: readDraft(saved) }])));

  get = (path: string): DraftState => this.store.get()[path] ?? EMPTY;
  private update(path: string, patch: Partial<DraftState>): void {
    this.store.set({ [path]: { ...this.get(path), ...patch } });
    if (!patch.draft) return;
    const { summary, description, amend, signOff } = patch.draft;
    uiState.set(KEY + path, summary || description || amend || signOff ? patch.draft : null);
  }

  change(path: string, patch: Partial<CommitDraft>): void {
    const { head, ...draft } = { ...this.get(path).draft, ...patch };
    this.update(path, { draft: draft.amend && head ? { ...draft, head } : draft });
  }
  setCommitting(path: string, committing: boolean): void { this.update(path, { committing }); }
  /** What Git has prepared for the merge, revert or cherry-pick that waits; null
   * when nothing does. It goes into an empty box, once: who clears it wants
   * another one. When the operation is over, or it is the turn of the next
   * commit, it goes again, unless something was changed in it. */
  suggest(path: string, prepared: string | null): void {
    const message = prepared === null ? null : joinMessage(splitMessage(prepared));
    const { suggested, writing, draft } = this.get(path);
    if (message === suggested) return;
    const own = joinMessage(draft) !== (suggested ?? '') && joinMessage(draft) !== '';
    const next = own ? null : message !== null && !draft.amend && !writing ? splitMessage(message) : { summary: '', description: '' };
    const changes = next !== null && joinMessage(next) !== joinMessage(draft);
    this.update(path, { suggested: message, ...(changes && { draft: { ...draft, ...next } }) });
  }

  /** After a commit with the message `sent`. What was typed since then stays,
   * and so does signing off: a habit, not part of one message. */
  committed(path: string, sent: Message): void {
    const { summary, description, signOff } = this.get(path).draft;
    this.update(path, { writing: null, replaced: null, draft: {
      ...EMPTY_DRAFT, signOff, summary: summary === sent.summary ? '' : summary, description: description === sent.description ? '' : description,
    } });
  }

  startWriting(path: string): symbol {
    const request = Symbol();
    this.update(path, { writing: request });
    return request;
  }
  stopWriting(path: string): void { this.update(path, { writing: null }); }
  /** False when the request was stopped or replaced: its result is unwanted. */
  finishWriting(path: string, request: symbol, message: string | null): boolean {
    const { writing, draft } = this.get(path);
    if (writing !== request) return false;
    if (message === null) this.stopWriting(path);
    else this.update(path, {
      writing: null, draft: { ...draft, ...splitMessage(message) },
      replaced: joinMessage(draft) ? { summary: draft.summary, description: draft.description } : null,
    });
    return true;
  }
  undoWriting(path: string): void {
    const { draft, replaced } = this.get(path);
    if (replaced) this.update(path, { draft: { ...draft, ...replaced }, replaced: null });
  }
}
