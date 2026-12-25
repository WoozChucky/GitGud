import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBackend, oid } from './fake-backend';
import { GRAPH_WINDOW, Workspace } from './workspace';

const PATH = '/src/alpha';
type Args = Record<string, any>;
let fake: ReturnType<typeof fakeBackend>;
let workspace: Workspace;
const notify = vi.fn();
const repo = () => workspace.repo(PATH)!;
const settle = () => new Promise(resolve => setTimeout(resolve));
/** Long before anything was read here. */
const LONG_AGO = -60_000;
const again = async (scope: 'all' | 'files' = 'all') => {
  const before = fake.calls('repo_overview').length + fake.calls('repo_files').length;
  await workspace.refresh(PATH, scope, LONG_AGO);
  return fake.calls('repo_overview').length + fake.calls('repo_files').length - before;
};

beforeEach(async () => {
  notify.mockClear();
  fake = fakeBackend();
  workspace = new Workspace(fake.backend, notify);
});
afterEach(() => { vi.restoreAllMocks(); });

describe('more of a long history', () => {
  /** The newest commit, and the answers of Git that are held back. Each is what
   * the history was when it was asked. */
  let newest: number, held: Array<{ limit: number; exclude: string[]; end: () => void; fail: () => void }>, hold: boolean;
  const top = () => repo().feed!.rows[0].oid, size = () => repo().feed!.rows.length;
  beforeEach(async () => {
    [newest, held, hold] = [5000, [], false];
    fake.handlers.repo_graph = ({ limit, exclude }: Args) => {
      const rows = Array.from({ length: limit }, (_, i) => ({ oid: oid(newest - i), refs: [], parents: [], lane: 0 }));
      const feed = { head_branch: exclude.join(), head_oid: rows[0].oid, rows, edges: [] };
      return hold ? new Promise((resolve, reject) => held.push({ limit, exclude, end: () => resolve(feed), fail: () => reject('gone') })) : feed;
    };
    await workspace.open(PATH);
    expect(size()).toBe(GRAPH_WINDOW);
    hold = true;
  });

  it('has the commit of a refresh that ends after it', async () => {
    const more = workspace.loadMore(PATH);
    newest++;
    const refresh = workspace.refresh(PATH);
    await settle();
    held[0].end();
    await more;
    held[1].end();
    await refresh;
    expect(held.map(({ limit }) => limit)).toEqual([GRAPH_WINDOW * 2, GRAPH_WINDOW * 2]);
    expect([top(), size(), repo().loadingMore]).toEqual([oid(newest), GRAPH_WINDOW * 2, false]);
    expect(await again()).toBe(0);
  });

  it('has the commit of a refresh that had begun before it', async () => {
    newest++;
    const refresh = workspace.refresh(PATH);
    await settle();
    const more = workspace.loadMore(PATH);
    held[0].end();
    await settle();
    expect(size()).toBe(GRAPH_WINDOW); // it did not ask for enough
    held[2].end();
    held[1].end();
    await Promise.all([refresh, more]);
    expect(held.map(({ limit }) => limit)).toEqual([GRAPH_WINDOW, GRAPH_WINDOW * 2, GRAPH_WINDOW * 2]);
    expect([top(), size(), repo().loadingMore]).toEqual([oid(newest), GRAPH_WINDOW * 2, false]);
    expect(await again()).toBe(0);
  });

  it('has the commit of a refresh that ends before it, and what was hidden then', async () => {
    const more = workspace.loadMore(PATH);
    newest++;
    workspace.setHidden(PATH, ['feat/search'], true);
    await settle();
    held[1].end();
    await settle();
    expect([top(), size()]).toEqual([oid(newest), GRAPH_WINDOW * 2]);
    held[0].end(); // what is older is not shown
    await more;
    expect(held.map(({ exclude }) => exclude)).toEqual([[], ['feat/search']]);
    expect([top(), size(), repo().loadingMore]).toEqual([oid(newest), GRAPH_WINDOW * 2, false]);
    expect(await again()).toBe(0);
  });

  it('is there when nothing else goes on, or when a refresh fails', async () => {
    const more = workspace.loadMore(PATH);
    await settle();
    const refresh = workspace.refresh(PATH);
    await settle();
    held[1].fail();
    await refresh;
    held[0].end();
    await more;
    expect([size(), held.length]).toEqual([GRAPH_WINDOW * 2, 2]);
  });

  it('is asked for once, however often something changes meanwhile', async () => {
    const more = workspace.loadMore(PATH);
    for (let i = 1; i <= 5; i++) {
      newest++;
      const refresh = workspace.refresh(PATH);
      await settle();
      held[i].end();
      await refresh;
      expect([top(), size()]).toEqual([oid(newest), GRAPH_WINDOW * 2]);
    }
    held[0].end();
    await more;
    expect([top(), held.length, repo().loadingMore]).toEqual([oid(newest), 6, false]);
  });

  it('can be asked for again when it fails', async () => {
    const more = workspace.loadMore(PATH);
    await settle();
    held[0].fail();
    await more;
    expect([size(), repo().window, repo().loadingMore, notify.mock.calls]).toEqual([GRAPH_WINDOW, GRAPH_WINDOW, false, [['gone', true]]]);
    hold = false;
    await workspace.loadMore(PATH);
    expect(size()).toBe(GRAPH_WINDOW * 2);
  });

  /** Commits, hidden branches, older commits, failures and the news of the
   * file watcher in any order. Whatever was dropped or came too late, the
   * watcher's last word must not be taken for old. */
  it('is right in the end, whatever comes first', async () => {
    const soon = async () => { for (let i = 0; i < 40; i++) await Promise.resolve(); };
    let seed = 1;
    const random = (below: number) => { seed = (seed * 48271) % 2147483647; return seed % below; };
    const wrong: number[] = [];
    for (let round = 0; round < 200; round++) {
      seed = round + 1;
      for (let i = 0; i < 5; i++) random(9);
      await workspace.reset();
      hold = false;
      await workspace.open(PATH);
      [held, hold] = [[], true];
      const news: number[] = [], answer = (i: number) => { const [{ end, fail }] = held.splice(i, 1); if (random(12)) end(); else fail(); };
      const tell = () => void workspace.changed(PATH, false, performance.now() - news.shift()!);
      for (let step = 0; step < 14; step++) {
        const what = random(10);
        if (what < 2) {
          newest++;
          news.push(performance.now());
          if (random(2)) void workspace.refresh(PATH); // a command of GitGud
        } else if (what === 2) workspace.setHidden(PATH, ['feat/search'], !repo().hidden.length);
        else if (what < 5) void workspace.loadMore(PATH);
        else if (what === 5 && news.length) tell();
        else if (held.length) answer(random(held.length));
        if (random(3)) await soon();
      }
      while (news.length) tell();
      for (await soon(); held.length; await soon()) held.shift()!.end();
      void workspace.changed(PATH, false, 60_000);
      for (await soon(); held.length; await soon()) held.shift()!.end();
      const { feed, hidden, window, loadingMore, error } = repo();
      if (top() !== oid(newest) || feed!.head_branch !== hidden.join() || size() !== window || loadingMore || error) wrong.push(round);
    }
    expect(wrong).toEqual([]);
  }, 30_000);

  it('is not put into a repository that is closed', async () => {
    const more = workspace.loadMore(PATH);
    await workspace.close(PATH);
    held[0].end();
    await more;
    expect([workspace.repo(PATH), held.length]).toEqual([undefined, 1]);
  });
});

describe('what cannot be read', () => {
  beforeEach(() => workspace.open(PATH));

  it('does not hide that a rebase has stopped when it is the history', async () => {
    fake.state.conflicts = [{ xy: 'UU', path: 'x.ts' }];
    fake.parts.rebase = () => ({ in_progress: true, head_name: 'refs/heads/main' });
    const graph = fake.handlers.repo_graph;
    fake.handlers.repo_graph = () => { throw 'bad object'; };
    await workspace.refresh(PATH);
    expect(repo()).toMatchObject({ error: 'bad object', conflicts: [{ path: 'x.ts' }], rebase: { in_progress: true } });
    expect(repo().feed!.rows).toHaveLength(3);
    fake.handlers.repo_graph = graph;
    expect([await again(), repo().error]).toEqual([1, null]);
    expect(await again()).toBe(0);
  });

  it('is asked for with the next saved file, and shown, when it is the history', async () => {
    const graph = fake.handlers.repo_graph;
    fake.handlers.repo_graph = () => { throw 'bad object'; };
    await workspace.refresh(PATH);
    fake.handlers.repo_graph = args => ({ ...graph(args) as object, head_branch: 'new' });
    const before = fake.calls('repo_graph').length;
    await workspace.changed(PATH, true, 60_000);
    expect(fake.calls('repo_graph').length - before).toBe(1);
    expect([repo().feed!.head_branch, repo().error]).toEqual(['new', null]);
    await workspace.changed(PATH, true, 60_000);
    await workspace.changed(PATH, false, 60_000);
    expect(fake.calls('repo_graph').length - before).toBe(1);
  });

  it.each([
    ['repo_graph', 'all'], ['repo_overview', 'all'], ['repo_lists', 'all'], ['repo_submodules', 'all'], ['repo_files', 'files'],
  ] as const)('is asked for again: %s', async (command, scope) => {
    await workspace.refresh(PATH);
    const answer = fake.handlers[command];
    fake.handlers[command] = () => { throw 'gone'; };
    await workspace.refresh(PATH, scope);
    fake.handlers[command] = answer;
    expect([await again(scope), await again(scope)]).toEqual([1, 0]);
  });

  it.each(['repo_overview', 'repo_lists'])('is asked for again when only a part of it is missing: %s', async command => {
    const answer = fake.handlers[command];
    fake.handlers[command] = async args => ({ ...await answer(args) as object, complete: false });
    await workspace.refresh(PATH);
    fake.handlers[command] = answer;
    expect([await again(), await again()]).toEqual([1, 0]);
  });
});

describe('a repository that is closed', () => {
  it.each([
    ['by itself', () => workspace.close(PATH)],
    ['with all others', () => workspace.reset()],
  ])('%s is read again when it is back', async (_, close) => {
    await workspace.open(PATH);
    expect(await again('files')).toBe(0);
    await close();
    workspace.addTab({ path: PATH, alias: null });
    expect(await again('files')).toBe(1);
  });
});

describe('a change of files', () => {
  let clock: number;
  const asked = async (onlyFiles: boolean, ago = 0) => {
    const before = ['repo_files', 'repo_overview'].map(name => fake.calls(name).length);
    await workspace.changed(PATH, onlyFiles, ago);
    return ['repo_files', 'repo_overview'].map((name, i) => fake.calls(name).length - before[i]);
  };
  const FILES = [1, 0], ALL = [0, 1], NOTHING = [0, 0];
  beforeEach(async () => {
    clock = 1e9;
    vi.spyOn(performance, 'now').mockImplementation(() => clock += .01);
    await workspace.open(PATH);
  });

  it('is a reason to read everything when that was long ago', async () => {
    expect(await asked(true)).toEqual(FILES);
    clock += 4 * 60_000;
    expect([await asked(true), await asked(false, 5 * 60_000)]).toEqual([FILES, NOTHING]);
    clock += 2 * 60_000;
    expect([await asked(true), await asked(true)]).toEqual([ALL, FILES]);
  });

  it('is one once when something is missing, and then not before long', async () => {
    const { repo_lists: lists } = fake.handlers;
    fake.handlers.repo_lists = () => { throw 'gone'; };
    await workspace.refresh(PATH);
    expect([await asked(true), await asked(true), await asked(true)]).toEqual([ALL, FILES, FILES]);
    clock += 6 * 60_000;
    expect([await asked(true), await asked(true)]).toEqual([ALL, FILES]);
    expect(await asked(false)).toEqual(ALL);
    // All was there in between, so that it is worth another try.
    fake.handlers.repo_lists = lists;
    await workspace.refresh(PATH);
    fake.handlers.repo_lists = () => { throw 'gone'; };
    await workspace.refresh(PATH);
    expect([await asked(true), await asked(true)]).toEqual([ALL, FILES]);
  });

  it('is none while everything is read, also when that came after something else', async () => {
    clock += 6 * 60_000;
    const { repo_files: files, repo_overview: overview } = fake.handlers;
    const ends: Array<() => void> = [];
    const wait = () => new Promise<void>(resolve => ends.push(resolve));
    fake.handlers.repo_files = async args => { await wait(); return files(args); };
    fake.handlers.repo_overview = async args => { await wait(); return overview(args); };
    const count = () => ['repo_files', 'repo_overview'].map(name => fake.calls(name).length), before = count();
    const running = workspace.refresh(PATH, 'files');
    void workspace.refresh(PATH);
    await settle();
    ends.shift()!();
    await settle();
    void workspace.changed(PATH, true, 0);
    ends.shift()!();
    await settle();
    ends.shift()!();
    await running;
    expect(count().map((now, i) => now - before[i])).toEqual([2, 1]);
  });

  it('is none for a tab that is not in front', async () => {
    await workspace.open('/src/beta');
    clock += 6 * 60_000;
    expect(await asked(true)).toEqual(FILES);
  });
});
