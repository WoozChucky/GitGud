import type { ChangeSide } from '../features/changes/ChangesList';
import { repoName } from '../features/repositories/library';
import type { Backend } from './backend';
import { OTHER_PROFILE } from '../shared/refusals';
import { locate } from './changes';
import { Store } from './store';
import type {
  Branch, CherryPickStatus, ConflictFile, GraphFeed, GraphRow, OpOutput, RebaseStatus, Remote, RemoteBranch,
  StashEntry, Status, Submodule, Tag, Worktree,
} from './types';
import { uiState } from './ui-state';

/** `parent` is the open repository this one is a submodule of. */
export type RepoTab = { path: string; alias: string | null; parent?: string | null };

/** Submodules follow the repository they belong to. */
function grouped(tabs: RepoTab[]): RepoTab[] {
  const isOpen = (path: string) => tabs.some(tab => tab.path === path);
  const withChildren = (tab: RepoTab): RepoTab[] => [tab, ...tabs.filter(other => other.parent === tab.path).flatMap(withChildren)];
  return tabs.filter(tab => !tab.parent || !isOpen(tab.parent)).flatMap(withChildren);
}

/** The repository and the submodules opened from it. */
export const familyOf = (tabs: RepoTab[], path: string): string[] =>
  [path, ...tabs.filter(tab => tab.parent === path).flatMap(tab => familyOf(tabs, tab.path))];

/** What comes of putting a tab into a gap between two others: 0 is in front of
 * the first, their number behind the last. `line` is the gap where it really
 * lands: submodules stay with their repository. Null when nothing changes. */
export function landing(tabs: RepoTab[], path: string, gap: number): { line: number; tabs: RepoTab[] } | null {
  const from = tabs.findIndex(tab => tab.path === path);
  if (from < 0 || gap > tabs.length) return null;
  const rest = tabs.filter((_, at) => at !== from);
  rest.splice(gap > from ? gap - 1 : gap, 0, tabs[from]);
  const moved = grouped(rest);
  if (moved.every((tab, at) => tab === tabs[at])) return null;
  const family = familyOf(tabs, path);
  const behind = moved.slice(moved.indexOf(tabs[from])).find(tab => !family.includes(tab.path));
  return { line: behind ? tabs.indexOf(behind) : tabs.length, tabs: moved };
}

/** The gap that takes a tab past one neighbour, to the left with `back`. A
 * repository passes another one with all its submodules, and a submodule only
 * those of the same repository. Null at the end. */
export function stepGap(tabs: RepoTab[], path: string, back: boolean): number | null {
  const from = tabs.findIndex(tab => tab.path === path), by = back ? -1 : 1;
  if (from < 0) return null;
  for (let gap = from; gap >= 0 && gap <= tabs.length; gap += by) if (landing(tabs, path, gap)) return gap;
  return null;
}

/** So far from the edges of the strip a dragged tab pulls the others along, in pixels. */
const EDGE = 40;
type Span = readonly number[]; // from left to right

/** The gap that the mouse is at while it drags a tab, from what is seen of the
 * strip and where every tab is: the left half of a tab is in front of it, the
 * right half behind. Beside the strip is like at its edge, because tabs out of
 * sight have to come into it first. */
export function gapAt(x: number, [left, right]: Span, tabs: readonly Span[]): number {
  const inside = Math.max(left, Math.min(right, x));
  return tabs.filter(([from, to]) => inside >= (from + to) / 2).length;
}

/** How strongly the mouse pulls the strip along while it drags a tab: from -1
 * for the left to 1 for the right, and 0 away from the edges. */
export function pull(x: number, [left, right]: Span): number {
  const edge = Math.max(1, Math.min(EDGE, (right - left) / 4));
  const into = (distance: number) => Math.max(0, Math.min(edge, distance));
  return (into(x - right + edge) - into(left + edge - x)) / edge;
}

/** The working changes, unless a commit is selected. */
export type Selection = { kind: 'wip' } | { kind: 'commit'; row: GraphRow };

/** Everything known about one repository. `null` means not loaded yet. */
export type RepoState = {
  status: Status | null;
  feed: GraphFeed | null;
  branches: Branch[] | null;
  remotes: Remote[] | null;
  remoteBranches: RemoteBranch[] | null;
  tags: Tag[] | null;
  stashes: StashEntry[] | null;
  worktrees: Worktree[] | null;
  submodules: Submodule[] | null;
  conflicts: ConflictFile[];
  rebase: RebaseStatus;
  cherryPick: CherryPickStatus;
  /** Newest commits requested; doubles when scrolling reaches the end. */
  window: number;
  maybeMore: boolean;
  loadingMore: boolean;
  selection: Selection;
  /** File of the selected commit shown in the centre. */
  commitFile: string | null;
  /** Working-tree file shown in the centre. */
  changedFile: { path: string; side: ChangeSide } | null;
  viewMode: 'path' | 'tree';
  /** Local branches left out of the graph. */
  hidden: string[];
  /** Labels of the operations that have not ended yet. */
  busy: string[];
  /** Those that change the index: the first runs, the others wait for it. */
  queue: string[];
  error: string | null;
  /** Asks the graph to scroll to a commit; a new object is a new request. */
  reveal: { oid: string } | null;
};

/** What `repo_overview` and `repo_lists` answer. `complete` is false when
 * something could not be read, which then counts as not there. */
type Overview = { status: Status; branches: Branch[]; conflicts: ConflictFile[]; rebase: RebaseStatus; cherry_pick: CherryPickStatus; complete: boolean };
type Lists = { remotes: Remote[]; remote_branches: RemoteBranch[]; tags: Tag[]; stashes: StashEntry[]; worktrees: Worktree[]; complete: boolean };

export type CommandLog = { title: string; output: string; failed: boolean };
export type WorkspaceState = {
  tabs: RepoTab[];
  active: string | null;
  repos: Record<string, RepoState>;
  /** Asks the top bar to scroll to a tab; a new object is a new request. */
  revealTab: { path: string } | null;
  /** Last git command, for the output panel. */
  log: CommandLog | null;
};

/** `files` is only the working tree and the index: far quicker to read. */
export type Scope = 'files' | 'all';

/** What somebody wants to have read, and by when it had changed, as
 * `performance.now()` counts. A refresh that began later has seen it. */
type Wanted = { scope: Scope; changed: number };

/** A refresh, what is asked for after it, and when both are done. */
type Running = { scope: Scope; again: Wanted | null; done: Promise<void> };

/** After so long a change of files is a reason to read everything again: not all
 * that is shown has a file that is watched, such as the folder of another
 * worktree. In milliseconds. */
const FULL_AGAIN = 5 * 60_000;

/** What has been read of a repository. The times are those when it began. */
type Read = {
  /** Of the last refresh, when it could read all of that. */
  files?: number;
  all?: number;
  /** Of the last one that was for everything, whether it could or not. */
  tried?: number;
  /** How many of those in a row have missed something. */
  misses: number;
};

export type Notify = (message: string, isError?: boolean) => void;
export type OperationOptions = {
  /** Shown when the operation succeeds. */
  done?: string;
  /** Shown instead of git's own text when it stops on conflicts. */
  conflict?: string;
  /** What the operation can have changed; everything unless told otherwise. */
  changes?: Scope;
  /** It changes the index, so it waits for others that do. */
  index?: boolean;
  /** Told when the profile was switched before its turn came, instead of the usual text. */
  dropped?: string;
  /** Handles the failure text instead of announcing it. */
  onError?: (text: string) => void;
};

/** A git operation from its start until the user has been told how it ended.
 * It outlives its tab. `over` resolves when git is done with it. */
type Operation = { path: string; title: string; index: boolean; failure: string | null; isOver: boolean; over: Promise<void> };

function signal(): [Promise<void>, () => void] {
  let send!: () => void;
  return [new Promise<void>(resolve => { send = resolve; }), send];
}

export const GRAPH_WINDOW = 500;
const HIDDEN_KEY = 'gg.hiddenBranches.', VIEW_KEY = 'gg.rpView.';

function readHidden(path: string): string[] {
  const saved = uiState.get(HIDDEN_KEY + path);
  return Array.isArray(saved) ? saved.filter(name => typeof name === 'string') : [];
}

function newRepo(path: string): RepoState {
  return {
    status: null, feed: null, branches: null, remotes: null, remoteBranches: null, tags: null, stashes: null,
    worktrees: null, submodules: null, conflicts: [], rebase: null, cherryPick: null,
    window: GRAPH_WINDOW, maybeMore: false, loadingMore: false,
    selection: { kind: 'wip' }, commitFile: null, changedFile: null,
    viewMode: uiState.get(VIEW_KEY + path) === 'tree' ? 'tree' : 'path',
    hidden: readHidden(path), busy: [], queue: [], error: null, reveal: null,
  };
}

const isOutput = (value: unknown): value is OpOutput => typeof value === 'object' && value !== null && 'stderr' in value;

const settled = <T,>(answer: Promise<T>): Promise<{ value: T } | { error: string }> =>
  answer.then(value => ({ value }), error => ({ error: String(error) }));

/** The line of git's output that says what went wrong. */
export function failureReason(text: string): string {
  const lines = text.split('\n').map(line => line.trim()).filter(line => line && !line.startsWith('hint:'));
  return lines.find(line => /^(error|fatal|CONFLICT|! \[)/i.test(line)) ?? lines[0] ?? text;
}

/** Open repositories and their state. Every method takes or captures the path
 * it works on, so a late answer can only ever land in its own repository. */
export class Workspace {
  readonly store = new Store<WorkspaceState>({ tabs: [], active: null, repos: {}, revealTab: null, log: null });
  private refreshing = new Map<string, Running>();
  private read = new Map<string, Read>();
  private activation = 0;
  private operations: Operation[] = [];
  /** The profile's end, and the switch that may bring it. */
  private departure = signal();
  private leaving: Promise<void> | null = null;
  /** For each repository that is opening, what was closed since it began. */
  private opening = new Set<{ closed: Set<string>; all: boolean }>();

  /** `dropped` says that nothing was done, because the profile was switched. */
  constructor(private backend: Backend, private notify: Notify, private dropped: () => string = () => OTHER_PROFILE) {}

  repo = (path: string): RepoState | undefined => this.store.get().repos[path];

  update(path: string, patch: Partial<RepoState> | ((repo: RepoState) => Partial<RepoState>)): void {
    this.store.set(({ repos }) => {
      const repo = repos[path];
      if (!repo) return {}; // closed meanwhile
      return { repos: { ...repos, [path]: { ...repo, ...(typeof patch === 'function' ? patch(repo) : patch) } } };
    });
  }

  // ---- tabs ----

  /** The newest request wins: opening is slow enough to pick another one, to
   * close the tab again or to switch the profile. Then there is no tab, and the
   * backend does not watch the repository either.
   * Resolves once everything is loaded; `onShown` runs as soon as the tab shows. */
  async open(path: string, parent: string | null = null, onShown?: () => void): Promise<boolean> {
    const activation = ++this.activation;
    if (!this.repo(path)) {
      let root: string;
      const meanwhile = { closed: new Set<string>(), all: false };
      this.opening.add(meanwhile);
      try {
        // A submodule is reached through its repository, not the recent list.
        root = (await this.backend.invoke<{ path: string }>('open_repo', parent ? { path, remember: false } : { path })).path;
      } catch (error) {
        if (!meanwhile.all) this.notify(String(error), true);
        return false;
      } finally {
        this.opening.delete(meanwhile);
      }
      if (meanwhile.all || meanwhile.closed.has(root) && !this.repo(root)) return false;
      this.addTab({ path: root, alias: null, ...(parent && { parent }) });
      path = root;
    }
    if (activation !== this.activation) return true;
    this.store.set({ active: path });
    onShown?.();
    await this.refresh(path);
    return true;
  }

  addTab(tab: RepoTab): void {
    this.store.set(({ tabs, repos }) => repos[tab.path] ? {} : { tabs: grouped([...tabs, tab]), repos: { ...repos, [tab.path]: { ...newRepo(tab.path), ...this.running(tab.path) } } });
  }

  /** Shows the start page while keeping the tabs open. */
  goHome(): void {
    this.activation++;
    this.store.set({ active: null });
  }

  /** Closes a repository together with its submodules. */
  close = (path: string): Promise<void> => this.closeTabs(familyOf(this.store.get().tabs, path));

  /** Keeps the tab, its submodules, and the repositories it sits under. */
  closeOthers(path: string): Promise<void> {
    const { tabs } = this.store.get();
    const keep = new Set(familyOf(tabs, path));
    for (let parent = tabs.find(tab => tab.path === path)?.parent; parent; parent = tabs.find(tab => tab.path === parent)?.parent) keep.add(parent);
    return this.closeTabs(tabs.map(tab => tab.path).filter(other => !keep.has(other)));
  }

  private async closeTabs(paths: string[]): Promise<void> {
    const { tabs, active, repos } = this.store.get();
    const closing = new Set(paths.filter(path => repos[path]));
    if (!closing.size) return;
    for (const { closed } of this.opening) closing.forEach(path => closed.add(path));
    closing.forEach(path => this.read.delete(path));
    const rest = tabs.filter(tab => !closing.has(tab.path));
    let next = active;
    if (active !== null && closing.has(active)) {
      this.activation++;
      // Back to the repository a submodule belongs to, else to a neighbour.
      const parent = tabs.find(tab => tab.path === active)?.parent;
      const index = tabs.findIndex(tab => closing.has(tab.path));
      next = (rest.find(tab => tab.path === parent) ?? rest[Math.min(index, rest.length - 1)])?.path ?? null;
    }
    this.store.set({ tabs: rest, active: next, repos: Object.fromEntries(Object.entries(repos).filter(([path]) => !closing.has(path))) });
    if (next !== active && next) void this.refresh(next);
    await Promise.all([...closing].map(path => this.backend.invoke('close_repo', { path }).catch(error => this.notify(String(error), true))));
  }

  setAlias(path: string, alias: string | null): void {
    this.store.set(({ tabs }) => ({ tabs: tabs.map(tab => tab.path === path ? { ...tab, alias } : tab) }));
  }

  /** Into a gap between two tabs, as `landing` counts them. */
  moveTab(path: string, gap: number): void {
    this.store.set(({ tabs }) => ({ tabs: landing(tabs, path, gap)?.tabs ?? tabs }));
  }

  /** Past one neighbour, and into sight. */
  stepTab(path: string, back: boolean): void {
    const gap = stepGap(this.store.get().tabs, path, back);
    if (gap === null) return;
    this.moveTab(path, gap);
    this.store.set({ revealTab: { path } });
  }

  /** Drops every tab, e.g. before another profile's are loaded. */
  async reset(): Promise<void> {
    const { tabs } = this.store.get();
    this.activation++;
    for (const meanwhile of this.opening) meanwhile.all = true;
    this.read.clear();
    this.store.set({ tabs: [], active: null, repos: {}, revealTab: null, log: null });
    await Promise.all(tabs.map(({ path }) => this.backend.invoke('close_repo', { path }).catch(() => {})));
  }

  label(path: string): string {
    return this.store.get().tabs.find(tab => tab.path === path)?.alias || repoName(path);
  }

  // ---- refresh ----

  /** One refresh per repository at a time. Requests that arrive meanwhile
   * share a single follow-up pass, and resolve once that one is done. Nothing is
   * read again that was read after it had `changed`. */
  refresh(path: string, scope: Scope = 'all', changed = performance.now()): Promise<void> {
    if (!this.repo(path)) return Promise.resolve(); // closed meanwhile
    const wanted: Wanted = { scope, changed };
    const running = this.refreshing.get(path);
    if (running) {
      const { again } = running;
      running.again = again ? { scope: again.scope === 'all' ? 'all' : scope, changed: Math.max(again.changed, changed) } : wanted;
      return running.done;
    }
    if (this.hasRead(path, wanted)) return Promise.resolve();
    const entry: Running = { scope, again: null, done: Promise.resolve() };
    entry.done = (async () => {
      try {
        for (let next: Wanted | null = wanted; next && this.repo(path) && !this.hasRead(path, next); next = entry.again) {
          Object.assign(entry, { scope: next.scope, again: null });
          const began = performance.now(), all = next.scope === 'all';
          const well = await (all ? this.load(path) : this.loadFiles(path));
          if (this.repo(path)) this.hasEnded(path, began, all, well);
        }
      } finally {
        this.refreshing.delete(path);
      }
    })();
    this.refreshing.set(path, entry);
    return entry.done;
  }

  private hasEnded(path: string, began: number, all: boolean, well: boolean): void {
    const before = this.read.get(path) ?? { misses: 0 }, time = well ? began : undefined;
    this.read.set(path, {
      ...before, files: time, ...(all && { all: time, tried: began, misses: well ? 0 : before.misses + 1 }),
    });
  }

  /** The file watcher has heard of a change `ago` milliseconds ago. GitGud's own
   * commands are heard of as well, but are followed by a refresh of their own,
   * which mostly has seen it. */
  changed(path: string, onlyFiles: boolean, ago: number): Promise<void> {
    const now = performance.now(), { tried, misses } = this.read.get(path) ?? { misses: 0 };
    const isRunning = this.refreshing.get(path)?.scope === 'all';
    // Also when something is missing since the last time, but only once: what is
    // missing twice may never be there.
    const isDue = path === this.store.get().active && !isRunning && (tried === undefined || misses === 1 || now - tried > FULL_AGAIN);
    return this.refresh(path, onlyFiles && !isDue ? 'files' : 'all', now - ago);
  }

  private hasRead(path: string, { scope, changed }: Wanted): boolean {
    const began = this.read.get(path)?.[scope];
    return began !== undefined && began > changed;
  }

  /** Whether all of it could be read, as with the next. */
  private async loadFiles(path: string): Promise<boolean> {
    try {
      const { status, conflicts } = await this.backend.invoke<{ status: Status; conflicts: ConflictFile[] }>('repo_files', { path });
      this.update(path, current => ({ status, conflicts, error: null, changedFile: current.changedFile && locate(status, current.changedFile) }));
      return true;
    } catch (error) {
      this.update(path, { error: String(error) });
      return false;
    }
  }

  private async load(path: string): Promise<boolean> {
    const { invoke } = this.backend;
    const core = this.loadCore(path);
    if (path !== this.store.get().active) return core;

    const nothing: Lists = { remotes: [], remote_branches: [], tags: [], stashes: [], worktrees: [], complete: false };
    const lists = invoke<Lists>('repo_lists', { path }).catch(() => nothing).then(({ remote_branches: remoteBranches, complete, ...others }) => {
      this.update(path, { ...others, remoteBranches });
      return complete;
    });
    // They take far longer.
    const submodules = invoke<Submodule[]>('repo_submodules', { path }).then(found => ({ found, well: true }), () => ({ found: [], well: false }))
      .then(({ found, well }) => { this.update(path, { submodules: found }); return well; });
    return (await Promise.all([core, lists, submodules])).every(Boolean);
  }

  /** Status, branches and history together, so that the graph never shows a
   * branch that the rest does not know. */
  private async loadCore(path: string): Promise<boolean> {
    const { invoke } = this.backend;
    const overview = settled(invoke<Overview>('repo_overview', { path }));
    for (let repo = this.repo(path); repo;) {
      const limit = repo.window;
      const [read, history] = await Promise.all([overview, settled(invoke<GraphFeed>('repo_graph', { path, limit, exclude: repo.hidden }))]);
      repo = this.repo(path);
      if ('error' in read) {
        this.update(path, { error: read.error });
        return false;
      }
      const { status, branches, conflicts, rebase, cherry_pick: cherryPick, complete } = read.value;
      const error = 'error' in history ? history.error : null, feed = 'error' in history ? null : history.value;
      // More was loaded meanwhile, perhaps before what this one has seen.
      if (feed && repo && repo.window !== limit) continue;
      this.update(path, current => ({
        status, branches, conflicts, rebase, cherryPick, error,
        ...(feed && { feed, maybeMore: feed.rows.length >= limit, selection: reselect(current.selection, feed) }),
        changedFile: current.changedFile && locate(status, current.changedFile),
      }));
      return complete && error === null;
    }
    return false;
  }

  async loadMore(path: string): Promise<void> {
    const repo = this.repo(path);
    if (!repo || repo.loadingMore || !repo.maybeMore) return;
    const { window, feed: before } = repo, limit = window * 2;
    // From now on a refresh asks for as many. One that ends meanwhile can have
    // seen something newer, and then this answer is not needed any more.
    this.update(path, { loadingMore: true, window: limit });
    const unlessRefreshed = (patch: Partial<RepoState>) => this.update(path, now => now.feed === before ? patch : {});
    try {
      const feed = await this.backend.invoke<GraphFeed>('repo_graph', { path, limit, exclude: repo.hidden });
      unlessRefreshed({ feed, maybeMore: feed.rows.length >= limit });
    } catch (error) {
      unlessRefreshed({ window });
      this.notify(String(error), true);
    } finally {
      this.update(path, { loadingMore: false });
    }
  }

  // ---- view state ----

  select(path: string, selection: Selection): void {
    this.update(path, { selection, commitFile: null, changedFile: null });
  }

  /** Selects a commit by id; false when it is outside the loaded window. */
  selectCommit(path: string, oid: string): boolean {
    const row = this.repo(path)?.feed?.rows.find(other => other.oid === oid);
    if (!row) return false;
    this.select(path, { kind: 'commit', row });
    this.update(path, { reveal: { oid } });
    return true;
  }

  setViewMode(path: string, viewMode: 'path' | 'tree'): void {
    uiState.set(VIEW_KEY + path, viewMode);
    this.update(path, { viewMode });
  }

  setHidden(path: string, names: string[], hidden: boolean): void {
    this.update(path, repo => ({ hidden: hidden ? [...new Set([...repo.hidden, ...names])] : repo.hidden.filter(name => !names.includes(name)) }));
    uiState.set(HIDDEN_KEY + path, this.repo(path)?.hidden ?? []);
    void this.refresh(path);
  }

  // ---- operations ----

  private running(path: string): Pick<RepoState, 'busy' | 'queue'> {
    const here = this.operations.filter(operation => operation.path === path);
    return { busy: here.map(({ title }) => title), queue: here.filter(({ index, isOver }) => index && !isOver).map(({ title }) => title) };
  }

  /** What changes the index of a repository or waits to do so. */
  indexChanges = (path: string): Operation[] => this.operations.filter(operation => operation.index && operation.path === path);

  /** Until all of them are over or the profile was left. */
  waitFor = async (operations: Operation[]): Promise<void> => {
    await Promise.race([Promise.all(operations.map(({ over }) => over)), this.departure[0]]);
  };

  /** Tells later whether the profile of now is still there. While it is being
   * switched, the answer waits for how that ends. */
  sameProfile = (): (() => Promise<boolean>) => {
    const { departure } = this;
    return async () => {
      while (this.leaving) await this.leaving;
      return departure === this.departure;
    };
  };

  /** `change` switches the profile. When it does, what still waits is dropped:
   * it would be done under the wrong name. */
  async leaveProfile(change: () => Promise<unknown>): Promise<void> {
    const changed = change();
    this.leaving = changed.then(() => {
      const [, leave] = this.departure;
      this.departure = signal();
      leave();
    }, () => {});
    try { await changed; } finally { this.leaving = null; }
  }

  /** Runs one git operation, then refreshes. Git's words go to the output
   * panel; a failure is also announced. Resolves to whether it succeeded.
   * Git locks the index while it changes it, and a second command would fail,
   * so those of one repository run in the order they were asked for. While the
   * profile is being switched all of them wait: the backend may have the next
   * one already, with its name and its logins. */
  async operate(path: string, title: string, run: () => Promise<unknown>, options: OperationOptions = {}): Promise<boolean> {
    const before = this.indexChanges(path), stays = this.sameProfile();
    const [over, end] = signal();
    const operation: Operation = { path, title, index: !!options.index, failure: null, isOver: false, over };
    this.operations.push(operation);
    this.update(path, this.running(path));
    const forget = () => {
      end();
      this.operations = this.operations.filter(other => other !== operation);
      this.update(path, this.running(path));
    };
    if (options.index) await this.waitFor(before);
    if (!await stays()) {
      forget();
      const text = options.dropped ?? this.dropped();
      if (options.onError) options.onError(text);
      else this.notify(text, true);
      return false;
    }
    let failure: string | null = null;
    let output = '';
    try {
      const result = await run();
      if (isOutput(result)) {
        output = [result.stdout, result.stderr].map(text => text.trim()).filter(Boolean).join('\n');
        if (result.code !== 0) failure = output || title;
      }
    } catch (error) {
      failure = output = String(error);
    }
    Object.assign(operation, { failure, isOver: true });
    end();
    this.update(path, this.running(path));
    await this.refresh(path, options.changes);
    forget();
    if (output || failure !== null) this.store.set({ log: { title: `${this.label(path)} — ${title}`, output, failed: failure !== null } });
    if (failure !== null) {
      const stopped = options.conflict && this.repo(path)?.conflicts.length;
      if (stopped) this.notify(options.conflict!, true);
      else if (options.onError) options.onError(failure);
      else this.notify(failureReason(failure), true);
      return false;
    }
    if (options.done) this.notify(options.done);
    return true;
  }
}

/** Keeps the selected commit across refreshes, unless it left the graph. */
function reselect(selection: Selection, feed: GraphFeed): Selection {
  if (selection.kind === 'wip') return selection;
  const row = feed.rows.find(other => other.oid === selection.row.oid);
  return row ? { kind: 'commit', row } : { kind: 'wip' };
}
