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
      const feed = { head_branch: 'main', head_oid: rows[0].oid, rows, edges: [] };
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
    await settle();
    expect(held.slice(2).map(({ limit }) => limit)).toEqual([GRAPH_WINDOW * 2]);
    held[2].end();
    await refresh;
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
    expect([top(), size()]).toEqual([oid(newest), GRAPH_WINDOW]);
    held[0].end();
    await settle();
    expect([top(), repo().loadingMore]).toEqual([oid(newest), true]); // what is older is not shown
    expect(held.slice(2).map(({ limit, exclude }) => [limit, exclude])).toEqual([[GRAPH_WINDOW * 2, ['feat/search']]]);
    held[2].end();
    await more;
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

  it('is one too when something is missing, but not while that is read', async () => {
    fake.handlers.repo_lists = () => { throw 'gone'; };
    await workspace.refresh(PATH);
    expect([await asked(true), await asked(true)]).toEqual([ALL, ALL]);
    const running = workspace.refresh(PATH);
    void workspace.changed(PATH, true, 60_000);
    const before = fake.calls('repo_files').length;
    await running;
    expect(fake.calls('repo_files').length - before).toBe(1);
  });

  it('is none for a tab that is not in front', async () => {
    await workspace.open('/src/beta');
    clock += 6 * 60_000;
    expect(await asked(true)).toEqual(FILES);
  });
});
