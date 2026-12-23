import { expect, it } from 'vitest';
import { folderFor } from './ClonePanel';
import { repoName } from './library';

it('names a repository after its last path segment', () => {
  expect([repoName('C:\\dev\\alpha\\'), repoName('/src/beta'), repoName('/')]).toEqual(['alpha', 'beta', '/']);
});

it('clones into the folder git itself would pick', () => {
  const folders = { 'https://github.com/o/r.git': 'r', 'https://github.com/o/r/': 'r', 'git@host:o/r.git': 'r', 'git@host:r': 'r', 'C:\\src\\r': 'r', 'https://x/o/my.repo': 'my.repo', '': '' };
  expect(Object.keys(folders).map(folderFor)).toEqual(Object.values(folders));
});
