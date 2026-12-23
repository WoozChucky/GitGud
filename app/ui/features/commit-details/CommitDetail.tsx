import type { ReactNode } from 'react';
import { splitMessage } from '../../app/drafts';
import { CommitFileList, type FileStatus } from './CommitFileList';
import './commit-detail.css';

export type CommitDetailProps = {
  row: { oid: string; author_name: string; parents: string[] };
  message: string;
  counts: string;
  avatarUrl: string | null;
  authored: string;
  statuses: FileStatus[];
  files: string[];
  selectedFile: string | null;
  viewMode: 'path' | 'tree';
  collapsed: Set<string>;
  /** Switches between the flat list and folders. */
  toggle: ReactNode;
  onSelect: (path: string) => void;
  onToggleFolder: (path: string) => void;
  onParent: (oid: string) => void;
};

export function CommitDetail(props: CommitDetailProps) {
  const { summary, description } = splitMessage(props.message);
  const initials = (props.row.author_name || '?').trim().slice(0, 1).toUpperCase();
  return <>
    <div id="rp-detail-msg">
      <div className="detail-subject">{summary}</div>
      {description && <pre className="detail-body">{description}</pre>}
    </div>
    <div id="rp-detail-author">
      <span className={'detail-avatar' + (props.avatarUrl ? '' : ' initials')}>
        {props.avatarUrl ? <img src={props.avatarUrl} alt="" /> : initials}
      </span>
      <span className="detail-author-name">{props.row.author_name}</span>
      <span className="detail-authored">{props.authored}</span>
    </div>
    <div id="rp-detail-parents">
      {(props.row.parents || []).map(parent => <button key={parent} className="parent-link" title={parent}
        onClick={() => props.onParent(parent)}>{parent.slice(0, 7)}</button>)}
    </div>
    <div id="rp-detail-files-head">
      <span id="rp-detail-counts">{props.counts}</span>
      {props.toggle}
    </div>
    <div id="rp-detail-files">
      <CommitFileList files={props.files} statuses={props.statuses} selectedFile={props.selectedFile}
        viewMode={props.viewMode} collapsed={props.collapsed} onSelect={props.onSelect} onToggleFolder={props.onToggleFolder} />
    </div>
  </>;
}
