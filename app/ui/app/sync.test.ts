import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBackend } from './fake-backend';
import { Sync } from './sync';
import { Workspace } from './workspace';

const MINUTE = 60_000;
let fake: ReturnType<typeof fakeBackend>;
let workspace: Workspace;
let minutes: number;
let sync: Sync;
const report = vi.fn(), poll = vi.fn(), arrived = vi.fn();
const fetches = () => fake.calls('fetch_in_background').map(args => args.path);
const pass = async (time: number) => { vi.advanceTimersByTime(time); sync.tick(); await vi.advanceTimersByTimeAsync(0); };

beforeEach(async () => {
  vi.useFakeTimers();
  report.mockClear();
  poll.mockClear();
  arrived.mockClear();
  minutes = 1;
  fake = fakeBackend();
  workspace = new Workspace(fake.backend, () => {});
  sync = new Sync({ backend: fake.backend, workspace, minutes: () => minutes, report, poll, arrived });
  await workspace.open('/src/alpha');
});
afterEach(() => vi.useRealTimers());

describe('background sync', () => {
  it('fetches the open repository at once, then once per interval', async () => {
    await pass(0);
    await pass(30_000);
    expect(fetches()).toEqual(['/src/alpha']);
    expect(report).toHaveBeenLastCalledWith('/src/alpha', { at: expect.any(Number), error: null });
    await pass(30_000);
    expect(fetches()).toHaveLength(2);
    await workspace.open('/src/beta');
    await pass(5_000);
    expect(fetches().at(-1)).toBe('/src/beta');
    expect(poll).toHaveBeenCalledOnce();
  });

  it('does nothing when switched off, out of sight, offline or without remotes', async () => {
    minutes = 0;
    await pass(MINUTE);
    minutes = 1;
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    await pass(MINUTE);
    hidden.mockRestore();
    const online = vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false);
    await pass(MINUTE);
    online.mockRestore();
    expect([fetches(), poll.mock.calls]).toEqual([[], []]);
    workspace.update('/src/alpha', { remotes: [] });
    await pass(MINUTE);
    expect(fetches()).toEqual([]);
  });

  it('keeps out of the way of commands, and a fetch by hand counts', async () => {
    workspace.update('/src/alpha', { busy: ['Pull'] });
    await pass(MINUTE);
    expect(fetches()).toEqual([]);
    workspace.update('/src/alpha', { busy: [] });
    sync.fetched('/src/alpha');
    await pass(30_000);
    expect(fetches()).toEqual([]);
    await pass(30_000);
    expect(fetches()).toHaveLength(1);
  });

  it('tells when the fetch brought commits for the current branch, and only then', async () => {
    const status = fake.handlers.repo_status({ path: '/src/alpha' }) as object;
    const now = (change: object) => { fake.handlers.repo_status = () => ({ ...status, ...change }); };
    await pass(0);
    expect(arrived).not.toHaveBeenCalled();
    now({ behind: 2 });
    await pass(MINUTE);
    await pass(MINUTE);
    expect(arrived.mock.calls).toEqual([['/src/alpha', 'origin/main', 2]]);
    expect(workspace.repo('/src/alpha')?.status?.behind).toBe(2);
    // Something else than the fetch changed it.
    now({ behind: 9, head_oid: 'other' });
    await pass(MINUTE);
    expect(arrived).toHaveBeenCalledOnce();
  });

  it('does not look when nothing has come', async () => {
    await pass(0);
    const looked = fake.calls('repo_status').length;
    await pass(MINUTE);
    expect(fake.calls('repo_status')).toHaveLength(looked + 1);
    fake.handlers.fetch_in_background = () => ({ ran: true, has_news: false });
    await pass(MINUTE);
    expect([fetches().length, fake.calls('repo_status').length]).toEqual([3, looked + 1]);
    expect(report).toHaveBeenLastCalledWith('/src/alpha', { at: expect.any(Number), error: null });
  });

  it('tells the reason of a failure and tries less often until one works', async () => {
    fake.handlers.fetch_in_background = () => { throw 'fatal: could not read Username\nhint: x'; };
    await pass(0);
    expect(report.mock.lastCall![1].error).toBe('fatal: could not read Username');
    await pass(MINUTE);
    expect(fetches()).toHaveLength(1);
    await pass(MINUTE);
    expect(fetches()).toHaveLength(2);
    for (let n = 0; n < 60; n++) await pass(MINUTE);
    expect(fetches().length).toBeLessThan(8);
    fake.handlers.fetch_in_background = () => ({ ran: true, has_news: false });
    await pass(15 * MINUTE);
    const before = fetches().length;
    await pass(MINUTE);
    expect(fetches()).toHaveLength(before + 1);
  });
});
