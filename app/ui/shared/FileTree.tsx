import { Fragment, type ReactNode } from 'react';

type TreeNode<T> = { dirs: Map<string, TreeNode<T>>; files: T[] };

type FileTreeProps<T extends { path: string }> = {
  items: T[];
  collapsed: Set<string>;
  onToggleFolder: (path: string) => void;
  renderFile: (item: T, depth: number) => ReactNode;
};

function buildTree<T extends { path: string }>(items: T[]): TreeNode<T> {
  const root: TreeNode<T> = { dirs: new Map(), files: [] };
  for (const item of items) {
    let node = root;
    for (const segment of item.path.split('/').slice(0, -1)) {
      let child = node.dirs.get(segment);
      if (!child) { child = { dirs: new Map(), files: [] }; node.dirs.set(segment, child); }
      node = child;
    }
    node.files.push(item);
  }
  return root;
}

function countFiles<T>(node: TreeNode<T>): number {
  return node.files.length + [...node.dirs.values()].reduce((count, child) => count + countFiles(child), 0);
}

export function FileTree<T extends { path: string }>(props: FileTreeProps<T>) {
  function rows(node: TreeNode<T>, prefix: string, depth: number): ReactNode[] {
    const output: ReactNode[] = [];
    for (const [name, child] of [...node.dirs.entries()].sort((a, b) => a[0].localeCompare(b[0]))) {
      const path = prefix ? prefix + '/' + name : name;
      const collapsed = props.collapsed.has(path);
      output.push(<div key={'dir:' + path} className="change-row tree-folder"
        style={{ paddingLeft: 12 + depth * 14 }} onClick={() => props.onToggleFolder(path)}>
        <span className="tree-caret">{collapsed ? '▸' : '▾'}</span>
        <span className="change-path tree-folder-name">{name}/</span>
        <span className="tree-count">{countFiles(child)}</span>
      </div>);
      if (!collapsed) output.push(...rows(child, path, depth + 1));
    }
    for (const item of node.files.slice().sort((a, b) => a.path.localeCompare(b.path))) {
      output.push(<Fragment key={'file:' + item.path}>{props.renderFile(item, depth)}</Fragment>);
    }
    return output;
  }
  return <>{rows(buildTree(props.items), '', 0)}</>;
}
