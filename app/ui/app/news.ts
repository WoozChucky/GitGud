import type { Host as Account, Issue, PullRequest } from '../shared/hosting';
import type { Backend } from './backend';
import { uiState } from './ui-state';

export type NewsKind = 'pulls' | 'issues';
type Item = Pick<PullRequest & Issue, 'number' | 'title' | 'author' | 'url'>;
/** The highest number seen so far, per repository. */
type Seen = Record<string, Partial<Record<NewsKind, number>>>;

type Host = {
  backend: Backend;
  /** The profile being shown; null while there is none to look for. */
  profile: () => string | null;
  paths: () => string[];
  wants: (kind: NewsKind) => boolean;
  found: (path: string, kind: NewsKind, items: Item[]) => void;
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
      for (const path of this.host.paths()) for (const kind of ['pulls', 'issues'] as const) {
        if (!this.host.wants(kind)) { this.remember(profile, path, kind, undefined); continue; }
        const { invoke } = this.host.backend;
        // Not connected, not supported or offline: the next look may do better.
        const items = await invoke<{ host: Account | null }>('integrations_status', { profile, path })
          .then(({ host }) => host && invoke<Item[]>(COMMANDS[kind], { host, stateFilter: 'open', limit: 50 })).catch(() => null);
        if (this.host.profile() !== profile) return;
        if (!items) continue;
        const before = this.seen(profile)[path]?.[kind];
        this.remember(profile, path, kind, Math.max(before ?? 0, ...items.map(item => item.number)));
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
    const before = profile === null ? undefined : this.seen(profile)[path]?.[kind];
    if (before !== undefined && number > before) this.remember(profile!, path, kind, number);
  }

  forget(profile: string): void { uiState.set(KEY + profile, null); }

  private seen(profile: string): Seen { return uiState.get(KEY + profile) as Seen | null ?? {}; }
  private remember(profile: string, path: string, kind: NewsKind, number: number | undefined): void {
    const seen = this.seen(profile);
    uiState.set(KEY + profile, { ...seen, [path]: { ...seen[path], [kind]: number } });
  }
}
