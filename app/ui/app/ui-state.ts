import type { Backend } from './backend';

type Snapshot = { imported: boolean; values: Record<string, unknown> };

const OURS = /^gg\.|^gitgud\.trello\.board$/;
/** localStorage has these as they are, and the others as JSON. */
const TEXT = /^gg\.(update\.told|clone\.source)$|^gg\.rpView\.|^gitgud\.trello\.board$/;
/** Private texts: they go to the file and nowhere else. */
const DRAFT = /^gg\.(pull-)?draft\./;

function fromLocal(key: string): unknown {
  const text = localStorage.getItem(key);
  if (text === null || TEXT.test(key)) return text;
  try { return JSON.parse(text); } catch { return null; }
}
/** GitGud up to 0.1.4 reads localStorage: going back to it must not lose the layout. */
function toLocal(key: string, value: unknown): void {
  if (DRAFT.test(key)) return;
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, TEXT.test(key) ? String(value) : JSON.stringify(value));
  } catch { /* full: the file has it */ }
}

/** Less than what uncovers the window in main.tsx, and long enough for a busy
 * computer: without the backend's answer there are no drafts. */
const PATIENCE = 8000;

function allLocal(): Record<string, unknown> {
  return Object.fromEntries(Object.keys(localStorage).filter(key => OURS.test(key)).map(key => [key, fromLocal(key)]).filter(([, value]) => value !== null));
}

/** What the interface remembers between starts: layout, notices and drafts.
 * The backend keeps it in a file, so that every interface finds it. Reading
 * needs no waiting, because all of it is loaded before anything is shown.
 * Values may have been written by somebody else: check them before use. */
class UiState {
  /** Null before `load`; until then only localStorage is there. */
  private values: Map<string, unknown> | null = null;
  private backend: Backend | null = null;

  /** Never fails: without an answer in time, the layout is the one in localStorage. */
  load = async (backend: Backend): Promise<void> => {
    this.backend = backend;
    let values: Record<string, unknown> = {}, readable = true, timer: ReturnType<typeof setTimeout> | undefined;
    try { values = allLocal(); } catch { readable = false; }
    const ask = async () => {
      const state = await backend.invoke<Snapshot>('ui_state_all');
      // An import happens only once, so it waits for a start that can read.
      return state.imported || !readable ? state : backend.invoke<Snapshot>('ui_state_import', { values });
    };
    try {
      const late = new Promise<never>((_, reject) => { timer = setTimeout(reject, PATIENCE); });
      ({ values } = await Promise.race([ask(), late]));
    } catch { /* see above */ }
    clearTimeout(timer);
    this.values = new Map(Object.entries(values));
    for (const [key, value] of this.values) toLocal(key, value);
  };

  /** Null when there is nothing. */
  get(key: string): unknown {
    return this.values ? this.values.get(key) ?? null : fromLocal(key);
  }

  /** Null forgets it. */
  set(key: string, value: unknown): void {
    if (value === null) this.values?.delete(key);
    else this.values?.set(key, value);
    toLocal(key, value);
    // Nobody waits for it, and it is not worth a message.
    this.backend?.invoke('ui_state_set', { key, value }).catch(() => {});
  }

  /** Everything whose key starts with `prefix`, by the rest of the key. */
  entries(prefix: string): Array<[string, unknown]> {
    return [...this.values ?? []].filter(([key]) => key.startsWith(prefix)).map(([key, value]) => [key.slice(prefix.length), value]);
  }
}

export const uiState = new UiState();
