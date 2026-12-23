import type { Backend } from './backend';
import { failureReason, type Workspace } from './workspace';

/** What the last look at a repository's remotes gave. */
export type Fetched = { at: number; error: string | null };

type Host = {
  backend: Backend;
  workspace: Workspace;
  /** Minutes between looks; 0 = only when asked. */
  minutes: () => number;
  report: (path: string, fetched: Fetched) => void;
  /** Time for the lists that come from a hosting provider to reload. */
  poll: () => void;
};

const TICK = 5_000, MINUTE = 60_000;
/** Remotes that keep failing are asked less and less, up to this often. */
const LONGEST_WAIT = 15 * MINUTE;

/** Looks for news without being asked: fetches the open repository and has its
 * pull requests and issues reload. Rests while the window is out of sight. */
export class Sync {
  private tries = new Map<string, { at: number; failures: number }>();
  private polled = Date.now();
  private running = false;

  constructor(private host: Host) {}

  start(): void {
    setInterval(this.tick, TICK);
    for (const event of ['focus', 'online']) window.addEventListener(event, this.tick);
  }

  /** A fetch the user asked for worked, so there is no need for one now. */
  fetched = (path: string): void => {
    this.tries.set(path, { at: Date.now(), failures: 0 });
    this.host.report(path, { at: Date.now(), error: null });
  };

  tick = (): void => {
    const wait = this.host.minutes() * MINUTE;
    if (!wait || document.hidden || !navigator.onLine) return;
    const now = Date.now();
    if (now - this.polled >= wait) {
      this.polled = now;
      this.host.poll();
    }
    const { active, repos } = this.host.workspace.store.get();
    const repo = active === null ? undefined : repos[active];
    if (active === null || this.running || !repo?.remotes?.length || repo.busy.length) return;
    const last = this.tries.get(active);
    if (last && now - last.at < Math.max(wait, Math.min(wait * 2 ** last.failures, LONGEST_WAIT))) return;
    void this.fetch(active);
  };

  /** New commits reach the screen through the file watcher. */
  private async fetch(path: string): Promise<void> {
    this.running = true;
    const failures = this.tries.get(path)?.failures ?? 0;
    try {
      // False: the user's own command is talking to the remotes right now.
      if (await this.host.backend.invoke<boolean>('fetch_in_background', { path })) this.fetched(path);
    } catch (error) {
      this.tries.set(path, { at: Date.now(), failures: failures + 1 });
      this.host.report(path, { at: Date.now(), error: failureReason(String(error).replace(/^git exited with [^:]*: /, '')) });
    } finally {
      this.running = false;
    }
  }
}
