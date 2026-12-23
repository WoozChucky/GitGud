import { expect, it } from 'vitest';
import { azureTokens, branchUrl, bugReport, commitUrl, pullRequestUrl, splitRemoteRef, webRoot } from './links';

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

it('finds the token page of an Azure DevOps organization', () => {
  for (const given of ['contoso', ' contoso/ ', 'dev.azure.com/contoso', 'https://ann@dev.azure.com/contoso/p/_git/app', 'https://contoso.visualstudio.com/p']) {
    expect(azureTokens(given)).toBe('https://dev.azure.com/contoso/_usersSettings/tokens');
  }
  for (const given of ['', 'https://dev.azure.com/', 'https://github.com/contoso']) expect(azureTokens(given)).toContain('learn.microsoft.com');
});

it('fills in the bug form with what is known', () => {
  const form = (about: Parameters<typeof bugReport>[0]) => Object.fromEntries(new URL(bugReport(about)).searchParams);
  expect(form({ version: '0.1.0', system: 'Windows 11 24H2 (26100), Git 2.56.1' }))
    .toEqual({ template: 'bug_report.yml', version: '0.1.0', system: 'Windows 11 24H2 (26100), Git 2.56.1' });
  expect(form(null)).toEqual({ template: 'bug_report.yml' });
  expect(new URL(bugReport(null, 'one\ntwo\n')).searchParams.get('output')).toBe('one\ntwo');
  const long = bugReport(null, Array.from({ length: 400 }, (_, n) => `${n} "é" went wrong`).join('\n'));
  expect(long.length).toBeLessThan(8000);
  expect(new URL(long).searchParams.get('output')).toMatch(/^\d+ "é" went wrong\n[^]*\n399 "é" went wrong$/);
});
