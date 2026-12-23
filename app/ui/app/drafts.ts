import { Store } from './store';

export type CommitDraft = { summary: string; description: string; amend: boolean; signOff: boolean };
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
};
const EMPTY: DraftState = { draft: EMPTY_DRAFT, writing: null, replaced: null };

/** Unfinished commit messages per repository. They outlive the panel, so
 * switching tabs loses neither the text nor an answer still on its way. */
export class Drafts {
  readonly store = new Store<Record<string, DraftState>>({});

  get = (path: string): DraftState => this.store.get()[path] ?? EMPTY;
  private update(path: string, patch: Partial<DraftState>): void {
    this.store.set({ [path]: { ...this.get(path), ...patch } });
  }

  change(path: string, patch: Partial<CommitDraft>): void {
    this.update(path, { draft: { ...this.get(path).draft, ...patch } });
  }
  /** After a commit. Signing off is a habit, not part of one message. */
  clear(path: string): void {
    this.update(path, { ...EMPTY, draft: { ...EMPTY_DRAFT, signOff: this.get(path).draft.signOff } });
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
