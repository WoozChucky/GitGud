import { Store } from './store';
import { uiState } from './ui-state';

type About = { path: string; repo: string };
/** Kept as facts rather than text, so they follow the language. */
export type NoticeFacts =
  | { kind: 'update'; version: string }
  | About & { kind: 'commits'; upstream: string; count: number }
  | About & { kind: 'pull' | 'issue'; number: number; title: string; author: string; url: string }
  /** Too many at once to list each. */
  | About & { kind: 'pulls' | 'issues'; count: number }
  /** Work that was in no commit when something was ended, and its copy. */
  | About & { kind: 'kept'; copy: string }
  | { kind: 'error'; text: string }
  /** The native interface can be tried. */
  | { kind: 'native' };
export type Notice = NoticeFacts & { id: string; at: number; read: boolean };

const KEY = 'gg.notices.', LIMIT = 100;
/** A newer GitGud, or the other interface, may have left others. */
const KNOWN: ReadonlySet<unknown> = new Set<NoticeFacts['kind']>(['update', 'commits', 'pull', 'issue', 'pulls', 'issues', 'error', 'native']);

function idOf(facts: NoticeFacts): string {
  switch (facts.kind) {
    case 'update': return 'update:' + facts.version;
    case 'commits': return ['commits', facts.path, facts.upstream].join('\0');
    case 'pull': case 'issue': return [facts.kind, facts.path, facts.number].join('\0');
    case 'pulls': case 'issues': return [facts.kind, facts.path].join('\0');
    case 'kept': return ['kept', facts.path, facts.copy].join('\0');
    case 'error': return 'error:' + facts.text;
    case 'native': return 'native';
  }
}

/** What happened while nobody was looking, newest first. Each profile has its
 * own list, which survives restarts. */
export class Notices {
  readonly store = new Store<{ items: Notice[] }>({ items: [] });
  private profile: string | null = null;

  load(profile: string): void {
    if (profile === this.profile) return;
    // What came in before the first profile was known belongs to that one.
    const early = this.profile === null ? this.store.get().items : [];
    this.profile = profile;
    const saved = uiState.get(KEY + profile);
    this.put([...early, ...Array.isArray(saved) ? (saved as Notice[]).filter(notice => KNOWN.has(notice?.kind)) : []]);
  }

  /** The same news again replaces the older entry. */
  add(facts: NoticeFacts, read = false): void {
    const id = idOf(facts);
    this.put([{ ...facts, id, at: Date.now(), read }, ...this.store.get().items.filter(item => item.id !== id)]);
  }

  setRead = (read: boolean, which: (notice: Notice) => boolean = () => true): void => {
    const { items } = this.store.get();
    if (items.some(item => item.read !== read && which(item))) this.put(items.map(item => item.read !== read && which(item) ? { ...item, read } : item));
  };

  remove = (id: string): void => this.put(this.store.get().items.filter(item => item.id !== id));
  clear = (): void => this.put([]);
  /** What is left of a profile that is not the one shown. */
  forget(profile: string): void { uiState.set(KEY + profile, null); }

  private put(list: Notice[]): void {
    const items = list.slice(0, LIMIT);
    this.store.set({ items });
    if (this.profile !== null) uiState.set(KEY + this.profile, items);
  }
}
