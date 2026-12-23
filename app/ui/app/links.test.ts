import { expect, it } from 'vitest';
import { branchUrl, commitUrl, pullRequestUrl, splitRemoteRef, webRoot } from './links';

const remote = (url: string) => ({ name: 'origin', url });

it('turns every git URL form into the web address, without credentials', () => {
  for (const url of ['git@github.com:o/r.git', 'ssh://git@github.com/o/r.git', 'ssh://git@github.com:22/o/r', 'https://github.com/o/r.git/', 'https://user:token@github.com/o/r']) {
    expect(webRoot(url)).toBe('https://github.com/o/r');
  }
  expect(webRoot('C:\\repos\\bare')).toBeNull();
  expect(webRoot('/srv/git/r.git')).toBeNull();
});

it('links commits, branches and pull requests per host', () => {
  expect(commitUrl(remote('git@gitlab.com:o/r.git'), 'abc')).toBe('https://gitlab.com/o/r/-/commit/abc');
  expect(branchUrl(remote('git@github.com:o/r.git'), 'feat/a b')).toBe('https://github.com/o/r/tree/feat/a%20b');
  expect(branchUrl(remote('https://git.corp.example/o/r'), 'x')).toBe('https://git.corp.example/o/r');
  expect(pullRequestUrl(remote('https://github.com/o/r'), 'main', 'feat/x')).toBe('https://github.com/o/r/compare/main...feat%2Fx?expand=1');
  expect(pullRequestUrl(remote('https://github.com/o/r'), null, 'x')).toBe('https://github.com/o/r/compare/x?expand=1');
  expect(pullRequestUrl(remote('/srv/r'), 'main', 'x')).toBeNull();
});

it('splits remote refs at the first slash only', () => {
  expect(splitRemoteRef('origin/feat/x')).toEqual({ remote: 'origin', branch: 'feat/x' });
  expect(splitRemoteRef('main')).toEqual({ remote: null, branch: 'main' });
});
