import type { AppState, SettingsTab } from './app';
import { locate } from './changes';
import type { Store } from './store';
import type { RepoState, Workspace } from './workspace';

type Place =
  | { view: 'settings'; tab: SettingsTab }
  | { view: 'focus' | 'home' }
  | { view: 'repo'; path: string; commit: string | null; commitFile: string | null; changedFile: RepoState['changedFile'] };

const LIMIT = 100;
/** Commits passed faster than this, as with a held arrow key, are not places. */
const PASSING = 400;

/** Staging a file moves it to the other list, but it is still the same file. */
const keyOf = (place: Place) => JSON.stringify(place.view === 'repo' ? { ...place, changedFile: place.changedFile?.path ?? null } : place);
const same = (a: Place, b: Place) => keyOf(a) === keyOf(b);

/** Where the user has been, to go back and forward as in a browser. */
export class History {
  private places: Place[] = [];
  private index = -1;
  private arrived = 0;
  private queued = false;

  constructor(private app: Store<AppState>, private workspace: Workspace) {
    app.subscribe(this.queue);
    workspace.store.subscribe(this.queue);
  }

  clear(): void {
    this.places = [];
    this.index = -1;
  }

  back = (): void => this.go(-1);
  forward = (): void => this.go(1);

  /** One step can be several updates; only where it ends counts. */
  private queue = (): void => {
    if (this.queued) return;
    this.queued = true;
    queueMicrotask(() => { this.queued = false; this.record(); });
  };

  private here(): Place {
    const { settingsTab, focusMode } = this.app.get();
    if (settingsTab !== null) return { view: 'settings', tab: settingsTab };
    if (focusMode) return { view: 'focus' };
    const { active: path } = this.workspace.store.get();
    const repo = path === null ? undefined : this.workspace.repo(path);
    if (path === null || !repo) return { view: 'home' };
    const { selection, commitFile, changedFile } = repo;
    return selection.kind === 'commit' ? { view: 'repo', path, commit: selection.row.oid, commitFile, changedFile: null }
      : { view: 'repo', path, commit: null, commitFile: null, changedFile };
  }

  private record(): void {
    const { ready, switching } = this.app.get();
    if (!ready || switching) return;
    const place = this.here(), last = this.places[this.index];
    if (last && same(place, last)) {
      this.places[this.index] = place;
      return;
    }
    const now = Date.now();
    const passing = now - this.arrived < PASSING && last?.view === 'repo' && place.view === 'repo' && last.path === place.path && last.commit !== null && place.commit !== null;
    this.arrived = now;
    this.places = [...this.places.slice(0, passing ? this.index : this.index + 1), place].slice(-LIMIT);
    this.index = this.places.length - 1;
  }

  private go(step: 1 | -1): void {
    this.record();
    const here = this.here();
    for (let index = this.index + step; index >= 0 && index < this.places.length; index += step) {
      const place = this.places[index];
      if (same(place, here) || !this.exists(place)) continue;
      this.index = index;
      this.arrived = 0;
      this.show(place);
      return;
    }
  }

  /** Tabs get closed, commits leave the graph and files get committed. */
  private exists(place: Place): boolean {
    if (place.view === 'focus') return this.workspace.store.get().tabs.length > 0;
    if (place.view !== 'repo') return true;
    const repo = this.workspace.repo(place.path);
    if (!repo) return false;
    if (place.commit !== null) return repo.feed?.rows.some(row => row.oid === place.commit) ?? false;
    return !place.changedFile || (repo.status !== null && locate(repo.status, place.changedFile) !== null);
  }

  private show(place: Place): void {
    const { workspace } = this;
    this.app.set({ settingsTab: place.view === 'settings' ? place.tab : null, ...(place.view !== 'settings' && { focusMode: place.view === 'focus' }) });
    if (place.view === 'home') workspace.goHome();
    if (place.view !== 'repo') return;
    const { path, commit, commitFile, changedFile } = place;
    if (workspace.store.get().active !== path) void workspace.open(path);
    const { selection, status } = workspace.repo(path)!;
    if (commit === null) {
      workspace.select(path, { kind: 'wip' });
      workspace.update(path, { changedFile: changedFile && status && locate(status, changedFile) });
    } else {
      if (selection.kind !== 'commit' || selection.row.oid !== commit) workspace.selectCommit(path, commit);
      workspace.update(path, { commitFile });
    }
  }
}
