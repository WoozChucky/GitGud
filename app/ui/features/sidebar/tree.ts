/** Branch names form folders at their slashes: `feat/a` sits in `feat`. */
export type Folder<T> = { path: string; name: string; folders: Folder<T>[]; items: T[] };

export function buildFolders<T>(items: T[], nameOf: (item: T) => string): Folder<T> {
  const root: Folder<T> = { path: '', name: '', folders: [], items: [] };
  for (const item of items) {
    let node = root;
    for (const segment of nameOf(item).split('/').slice(0, -1)) {
      const path = node.path ? node.path + '/' + segment : segment;
      let next = node.folders.find(folder => folder.path === path);
      if (!next) {
        next = { path, name: segment, folders: [], items: [] };
        node.folders.push(next);
      }
      node = next;
    }
    node.items.push(item);
  }
  return root;
}

export const countItems = <T,>(folder: Folder<T>): number => folder.items.length + folder.folders.reduce((sum, child) => sum + countItems(child), 0);
export const allItems = <T,>(folder: Folder<T>): T[] => [...folder.items, ...folder.folders.flatMap(allItems)];
