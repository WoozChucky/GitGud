import { expect, it } from 'vitest';
import { allItems, buildFolders, countItems } from './tree';

it('groups names by their slashes at any depth', () => {
  const root = buildFolders(['main', 'feat/a', 'feat/ui/b', 'fix/a'], name => name);
  expect(root.items).toEqual(['main']);
  expect(root.folders.map(folder => folder.path)).toEqual(['feat', 'fix']);
  expect(root.folders[0].folders[0]).toMatchObject({ path: 'feat/ui', name: 'ui', items: ['feat/ui/b'] });
  expect(countItems(root)).toBe(4);
  expect(allItems(root.folders[0])).toEqual(['feat/a', 'feat/ui/b']);
});
