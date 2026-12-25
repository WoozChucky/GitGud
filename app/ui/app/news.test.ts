import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBackend, hostOf } from './fake-backend';
import { News, type NewsKind } from './news';
import { uiState } from './ui-state';

const item = (number: number) => ({ number, title: 'T' + number, author: { login: 'ann', avatar_url: null }, url: 'https://x/' + number });
let fake: ReturnType<typeof fakeBackend>;
let wanted: Record<NewsKind, boolean>;
let profile: string | null;
let news: News;
let paths: string[];
let origin: string;
const found = vi.fn();
const start = () => new News({ backend: fake.backend, profile: () => profile, paths: () => paths, wants: kind => wanted[kind], found });
const later = () => { vi.setSystemTime(Date.now() + 5 * 60_000); return news.look(); };
const numbers = () => found.mock.calls.map(([, kind, items]) => [kind, items.map((one: { number: number }) => one.number)]);

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  localStorage.clear();
  found.mockClear();
  fake = fakeBackend();
  fake.handlers.integrations_status = ({ profile }) => ({ provider: 'github', repo: null, has_token: true, host: { ...hostOf(profile), repo: { owner: origin, name: 'shop' } } });
  wanted = { pulls: true, issues: true };
  profile = 'default';
  paths = ['/src/alpha'];
  origin = 'example';
  fake.handlers.repo_pulls = () => [item(7), item(3)];
  news = start();
  return () => { vi.useRealTimers(); };
});

describe('news from the host', () => {
  it('learns where things stand first, then tells about newer ones once, oldest first', async () => {
    await news.look();
    expect(found).not.toHaveBeenCalled();
    fake.handlers.repo_pulls = () => [item(9), item(8), item(3)];
    fake.handlers.repo_issues = () => [item(1)];
    await news.look();
    expect(found).not.toHaveBeenCalled(); // too soon to ask again
    await later();
    await later();
    expect(numbers()).toEqual([['pulls', [8, 9]], ['issues', [1]]]);
  });

  it('tells about what was opened while the app was closed', async () => {
    await news.look();
    news = start();
    fake.handlers.repo_pulls = () => [item(8)];
    await news.look();
    expect(numbers()).toEqual([['pulls', [8]]]);
  });

  it('leaves out what the user opened, and stays quiet when the host does not answer', async () => {
    await news.look();
    news.known('/src/alpha', 'pulls', 8);
    fake.handlers.repo_pulls = () => { throw 'offline'; };
    await later();
    fake.handlers.repo_pulls = () => [item(8), item(7)];
    await later();
    expect(found).not.toHaveBeenCalled();
  });

  it('asks only for what is wanted, and starts afresh when that is switched on again', async () => {
    await news.look();
    wanted.pulls = false;
    const before = fake.calls('repo_pulls').length;
    await later();
    expect(fake.calls('repo_pulls')).toHaveLength(before);
    wanted.pulls = true;
    fake.handlers.repo_pulls = () => [item(20)];
    await later();
    expect(found).not.toHaveBeenCalled();
  });

  it('tells nothing when it was switched off or its tab closed meanwhile', async () => {
    await news.look();
    fake.handlers.repo_pulls = () => { wanted.pulls = false; return [item(8)]; };
    await later();
    wanted.pulls = true;
    fake.handlers.repo_pulls = () => { paths = []; return [item(9)]; };
    const asked = fake.calls('repo_issues').length;
    await later();
    expect(found).not.toHaveBeenCalled();
    expect(fake.calls('repo_issues')).toHaveLength(asked);
    // It is told when somebody opens it again.
    paths = ['/src/alpha'];
    fake.handlers.repo_pulls = () => [item(9)];
    await later();
    expect(numbers()).toEqual([['pulls', [9]]]);
  });

  it('only learns when the origin is another repository', async () => {
    await news.look();
    origin = 'me';
    fake.handlers.repo_pulls = () => [item(90)];
    fake.handlers.repo_issues = () => [item(50)];
    await later();
    expect(found).not.toHaveBeenCalled();
    fake.handlers.repo_pulls = () => [item(91), item(90)];
    await later();
    expect(numbers()).toEqual([['pulls', [91]]]);
  });

  it('knows an earlier origin again, however it is written', async () => {
    await news.look();
    origin = 'Example';
    fake.handlers.repo_pulls = () => [item(8), item(7)];
    await later();
    origin = 'me';
    fake.handlers.repo_pulls = () => [item(90)];
    await later();
    news = start();
    origin = 'example';
    fake.handlers.repo_pulls = () => [item(9), item(8)];
    await later();
    expect(numbers()).toEqual([['pulls', [8]], ['pulls', [9]]]);
  });

  it('goes on from what an older version saved', async () => {
    uiState.set('gg.news.default', { '/src/alpha': { pulls: 7 } });
    fake.handlers.repo_pulls = () => [item(8)];
    await news.look();
    expect(numbers()).toEqual([['pulls', [8]]]);
  });

  it('tells once about a repository that is open in two folders', async () => {
    paths = ['/src/alpha', '/src/beta'];
    await news.look();
    fake.handlers.repo_pulls = () => [item(9)];
    await later();
    expect(numbers()).toEqual([['pulls', [9]]]);
    // Switched off and on again, no folder remembers what was before.
    wanted.pulls = false;
    paths = ['/src/alpha'];
    await later();
    wanted.pulls = true;
    fake.handlers.repo_pulls = () => [item(20)];
    await later();
    expect(numbers()).toHaveLength(1);
  });

  it('drops an answer that belongs to the previous profile', async () => {
    await news.look();
    fake.handlers.repo_pulls = () => { profile = 'work'; return [item(8)]; };
    await later();
    expect(found).not.toHaveBeenCalled();
    profile = null;
    const before = fake.calls('repo_pulls').length;
    await later();
    expect(fake.calls('repo_pulls')).toHaveLength(before);
  });
});
