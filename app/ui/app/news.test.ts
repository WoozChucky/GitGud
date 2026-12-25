import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBackend, hostOf } from './fake-backend';
import { News, type NewsKind } from './news';

const item = (number: number) => ({ number, title: 'T' + number, author: { login: 'ann', avatar_url: null }, url: 'https://x/' + number });
let fake: ReturnType<typeof fakeBackend>;
let wanted: Record<NewsKind, boolean>;
let profile: string | null;
let news: News;
const found = vi.fn();
const start = () => new News({ backend: fake.backend, profile: () => profile, paths: () => ['/src/alpha'], wants: kind => wanted[kind], found });
const later = () => { vi.setSystemTime(Date.now() + 5 * 60_000); return news.look(); };
const numbers = () => found.mock.calls.map(([, kind, items]) => [kind, items.map((one: { number: number }) => one.number)]);

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  localStorage.clear();
  found.mockClear();
  fake = fakeBackend();
  fake.handlers.integrations_status = ({ profile }) => ({ provider: 'github', repo: null, has_token: true, host: hostOf(profile) });
  wanted = { pulls: true, issues: true };
  profile = 'default';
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
