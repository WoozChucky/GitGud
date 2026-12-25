import { useEffect, useState } from 'react';
import type { ConflictFile } from '../../app/types';
import { Modal } from '../../shared/Modal';
import './conflicts.css';

export type ConflictResolverProps = {
  files: ConflictFile[];
  labels: {
    conflicts: string;
    conflictsHint: string;
    /** What happened to the file on each side, from git's two letters. */
    kind: (xy: string) => string;
    openInTool: string;
    openInToolTitle: string;
    stage: string;
    stageResolvedTitle: string;
    ours: string;
    oursTitle: string;
    theirs: string;
    theirsTitle: string;
    manualEdit: string;
    manualEditTitle: string;
    delete: string;
    deleteTitle: string;
    cancel: string;
    save: string;
    editTitle: (path: string) => string;
    editHint: string;
  };
  /** Resolves false when the conflict could not be resolved. */
  onResolve: (file: ConflictFile, strategy: string, content?: string) => Promise<boolean>;
  onOpenTool: (file: ConflictFile) => void;
  /** The file with a text that is nowhere but here, or null. */
  onUnsaved?: (path: string | null) => void;
};

export function ConflictResolver(props: ConflictResolverProps) {
  const [editing, setEditing] = useState<ConflictFile | null>(null);
  const [content, setContent] = useState('');
  const [saving, setSaving] = useState(false);
  const { onUnsaved } = props;
  const unsaved = editing && content !== (editing.worktree ?? '') ? editing.path : null;
  useEffect(() => {
    onUnsaved?.(unsaved);
    return () => onUnsaved?.(null);
  }, [onUnsaved, unsaved]);

  function openEdit(file: ConflictFile) {
    setEditing(file);
    setContent(file.worktree ?? '');
  }

  /** The merged text stays open when saving fails; it exists nowhere else. */
  async function save() {
    if (!editing || saving) return;
    setSaving(true);
    const saved = await props.onResolve(editing, 'manual', content);
    setSaving(false);
    if (saved) setEditing(null);
  }

  return <>
    {props.files.length > 0 && <div id="conflicts-panel">
      <div id="conflicts-head">
        <h3>{props.labels.conflicts}</h3>
        <p className="hint">{props.labels.conflictsHint}</p>
      </div>
      <div id="conflicts-list">{props.files.map(file => <div className="conflict-row" key={file.path}>
        <span className="badge" title={file.xy}>{props.labels.kind(file.xy)}</span>
        <span className="conflict-path" title={file.path}>{file.path}</span>
        {file.error && <span className="conflict-error">{file.error}</span>}
        <span className="conflict-actions">
          <button title={props.labels.openInToolTitle} onClick={() => props.onOpenTool(file)}>{props.labels.openInTool}</button>
          <button title={props.labels.stageResolvedTitle} disabled={file.worktree == null || file.has_markers} onClick={() => void props.onResolve(file, 'accept')}>{props.labels.stage}</button>
          <button title={props.labels.oursTitle} disabled={!file.has_ours} onClick={() => void props.onResolve(file, 'ours')}>{props.labels.ours}</button>
          <button title={props.labels.theirsTitle} disabled={!file.has_theirs} onClick={() => void props.onResolve(file, 'theirs')}>{props.labels.theirs}</button>
          <button title={props.labels.manualEditTitle} disabled={file.binary || file.worktree == null} onClick={() => openEdit(file)}>{props.labels.manualEdit}</button>
          <button title={props.labels.deleteTitle} onClick={() => void props.onResolve(file, 'delete')}>{props.labels.delete}</button>
        </span>
      </div>)}</div>
    </div>}
    {editing && <Modal overlayId="conflict-edit-overlay" cardId="conflict-edit-modal" label={props.labels.editTitle(editing.path)}
      onEscape={() => setEditing(null)}>
        <h3 id="conflict-edit-title">{props.labels.editTitle(editing.path)}</h3>
        <p className="hint">{props.labels.editHint}</p>
        <textarea id="conflict-edit-input" rows={14} spellCheck={false} data-autofocus value={content}
          onChange={event => setContent(event.target.value)}
          onKeyDown={event => {
            if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
            event.preventDefault();
            void save();
          }}/>
        <div id="conflict-edit-actions">
          <button id="conflict-edit-cancel" onClick={() => setEditing(null)}>{props.labels.cancel}</button>
          <button id="conflict-edit-save" disabled={saving} onClick={() => void save()}>{props.labels.save}</button>
        </div>
    </Modal>}
  </>;
}
