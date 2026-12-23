import type { KeyboardEvent } from 'react';
import { FileTree } from '../../shared/FileTree';

export type FileStatus = { path: string; status: string };
export type FileItem = { path: string; status: string };
export type CommitFileListProps = {
  files: string[];
  statuses: FileStatus[];
  selectedFile: string | null;
  viewMode: 'path' | 'tree';
  collapsed: Set<string>;
  onSelect: (path: string) => void;
  onToggleFolder: (path: string) => void;
};

function FileRow({ item, depth, tree, selected, onSelect }: {
  item: FileItem; depth: number; tree: boolean; selected: boolean; onSelect: (path: string) => void;
}) {
  const slash = item.path.lastIndexOf('/');
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget || (event.key !== 'Enter' && event.key !== ' ')) return;
    event.preventDefault();
    onSelect(item.path);
  }
  return <div className={'change-row detail-file-row' + (selected ? ' selected' : '')}
    tabIndex={0} data-file={item.path} style={{ paddingLeft: 12 + depth * 14 }}
    onClick={() => onSelect(item.path)} onKeyDown={onKeyDown}>
    <span className={'state detail-glyph st-' + item.status.toLowerCase()}>{item.status}</span>
    <span className="change-path" title={item.path}>
      {!tree && slash > 0 && <span className="change-folder">{item.path.slice(0, slash + 1)}</span>}
      <span className="change-name">{item.path.slice(slash + 1)}</span>
    </span>
  </div>;
}

export function CommitFileList(props: CommitFileListProps) {
  const statusOf = new Map(props.statuses.map(({ path, status }) => [path, status]));
  const items = props.files.map(path => ({ path, status: statusOf.get(path) || 'M' }));
  const row = (item: FileItem, depth: number) => <FileRow key={item.path} item={item} depth={depth} tree={props.viewMode === 'tree'}
    selected={props.selectedFile === item.path} onSelect={props.onSelect} />;

  return <>{props.viewMode === 'tree'
    ? <FileTree items={items} collapsed={props.collapsed} onToggleFolder={props.onToggleFolder} renderFile={row} />
    : items.map(item => row(item, 0))}</>;
}
