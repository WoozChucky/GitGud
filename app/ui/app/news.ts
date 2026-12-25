import type { Host as Account, Issue, PullRequest } from '../shared/hosting';
import type { Backend } from './backend';
import { uiState } from './ui-state';

export type NewsKind = 'pulls' | 'issues';
type Item = Pick<PullRequest & Issue, 'number' | 'title' | 'author' | 'url'>;
/** The highest number seen so far, by folder, and the repository at the host
 * that it is of, as `place` names it. The remote can be changed to another one.
 * Undefined when an older version has saved it. What was seen at an earlier
 * remote is kept under the name of that one. */
type Seen = Record<string, Partial<Record<NewsKind, number>> & { at?: string }>;
/** The native interface saves the same. Hosts do not tell upper from lower case. */
const place = ({ provider, server, repo }: Account) => [provider, server, repo.owner + '/' + repo.name].filter(Boolean).join(' ').toLowerCase();

type Host = {
  backend: Backend;
  /** The profile being shown; null while there is none to look for. */
  profile: () => string | null;
  paths: () => string[];
  wants: (kind: NewsKind) => boolean;
  found: (path: string, kind: NewsKind, items: Item[]) => void;
};

const highest = (kind: NewsKind, ...all: (Seen[string] | undefined)[]) => {
  const numbers = all.flatMap(seen => seen?.[kind] ?? []);
  return numbers.length ? { [kind]: Math.max(...numbers) } : {};
};

const KEY = 'gg.news.', WAIT = 5 * 60_000;
const COMMANDS = { pulls: 'repo_pulls', issues: 'repo_issues' } as const;

/** Finds pull requests and issues opened since the last look, in every open
 * repository. Hosts only ever count up, so one number per list is enough to
 * remember, also across restarts. */
export class News {
  private last = { profile: '', at: 0 };
  private running = false;

  constructor(private host: Host) {}

  look = async (): Promise<void> => {
    const profile = this.host.profile();
    if (profile === null || this.running || (this.last.profile === profile && Date.now() - this.last.at < WAIT)) return;
    this.last = { profile, at: Date.now() };
    this.running = true;
    try {
      this.forgetUnwanted(profile);
      for (const path of this.host.paths()) for (const kind of ['pulls', 'issues'] as const) {
        // Switched off, or closed by now.
        const isWanted = () => this.host.wants(kind) && this.host.paths().includes(path);
        if (!isWanted()) continue;
        const { invoke } = this.host.backend;
        // Not connected, not supported or offline: the next look may do better.
        const found = await invoke<{ host: Account | null }>('integrations_status', { profile, path })
          .then(async ({ host }) => host && { at: place(host), items: await invoke<Item[]>(COMMANDS[kind], { host, stateFilter: 'open', limit: 50 }) }).catch(() => null);
        if (this.host.profile() !== profile) return;
        if (!found || !isWanted()) continue;
        const { at, items } = found;
        const { [path]: own, ...others } = this.seen(profile);
        const isOther = own?.at !== undefined && own.at !== at;
        const mine = isOther ? { at } : { ...own, at };
        // It can become the origin again.
        if (isOther) others[own.at!] = { at: own.at, ...highest('pulls', others[own.at!], own), ...highest('issues', others[own.at!], own) };
        // The same repository can be open in several folders. What was told for
        // one of them is no news for the others.
        const known = [mine, ...Object.values(others)].flatMap(seen => seen.at === at && seen[kind] !== undefined ? [seen[kind]] : []);
        const before = known.length ? Math.max(...known) : undefined;
        uiState.set(KEY + profile, { ...others, [path]: { ...mine, [kind]: Math.max(before ?? 0, ...items.map(item => item.number)) } });
        // The first look only learns where things stand.
        const fresh = before === undefined ? [] : items.filter(item => item.number > before);
        if (fresh.length) this.host.found(path, kind, fresh.sort((a, b) => a.number - b.number));
      }
    } finally {
      this.running = false;
    }
  };

  /** One the user has just opened is no news to them. */
  known(path: string, kind: NewsKind, number: number): void {
    const profile = this.host.profile();
    if (profile === null) return;
    const seen = this.seen(profile), before = seen[path]?.[kind];
    if (before !== undefined && number > before) uiState.set(KEY + profile, { ...seen, [path]: { ...seen[path], [kind]: number } });
  }

  forget(profile: string): void { uiState.set(KEY + profile, null); }

  private seen(profile: string): Seen { return uiState.get(KEY + profile) as Seen | null ?? {}; }
  /** Switched on again, it starts from where things stand then. */
  private forgetUnwanted(profile: string): void {
    const seen = this.seen(profile);
    const unwanted = (['pulls', 'issues'] as const).filter(kind => !this.host.wants(kind) && Object.values(seen).some(one => one[kind] !== undefined));
    if (!unwanted.length) return;
    uiState.set(KEY + profile, Object.fromEntries(Object.entries(seen).map(([path, one]) => [path, { ...one, ...Object.fromEntries(unwanted.map(kind => [kind, undefined])) }])));
  }
}
