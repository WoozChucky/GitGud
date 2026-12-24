import { useState, useSyncExternalStore } from 'react';
import { splitChanges } from '../../app/changes';
import { useApp, useAppState } from '../../app/context';
import { useStore } from '../../app/store';
import type { GraphRow } from '../../app/types';
import type { RepoState } from '../../app/workspace';
import { Icon } from '../../shared/Icon';
import { useAsync } from '../../shared/useAsync';
import { ChangesList } from '../changes/ChangesList';
import { CommitComposer } from '../changes/CommitComposer';
import { CommitDetail } from '../commit-details/CommitDetail';
import type { FileStatus } from '../commit-details/CommitFileList';
import { ConflictResolver } from '../conflicts/ConflictResolver';
import { openMenu } from '../overlays/overlays';

export function RightPane({ path, repo }: { path: string; repo: RepoState }) {
  const { selection } = repo;
  return <aside id="right-pane">
    <OperationBanner path={path} repo={repo}/>
    {repo.conflicts.length > 0 && <Conflicts path={path} repo={repo}/>}
    {selection.kind === 'commit' ? <Commit key={path + selection.row.oid} path={path} repo={repo} row={selection.row}/> : <Changes key={path} path={path} repo={repo}/>}
  </aside>;
}

/** A stopped rebase or cherry-pick, with the way forward and the way out. */
function OperationBanner({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const kind = repo.rebase?.in_progress ? 'rebase' : repo.cherryPick?.in_progress ? 'cherry_pick' : null;
  if (!kind) return null;
  const branch = repo.rebase?.head_name?.replace(/^refs\/heads\//, '') ?? '';
  const text = kind === 'rebase' ? t('tabs.branches.rebasing', { branch }) : t('tabs.changes.cherryPicking', { oid: repo.cherryPick?.picked_oid?.slice(0, 7) ?? '' });
  const conflicts = repo.conflicts.length;
  return <div id="operation-banner" role="status">
    <div><strong>{text}</strong><span className="hint">{conflicts ? t('tabs.changes.conflictsLeft', { n: conflicts }) : t('tabs.changes.readyToContinue')}</span></div>
    <button className="btn-primary" disabled={conflicts > 0 || repo.busy.length > 0} title={t('common.continueTitle')} onClick={() => void app.commands.continueOperation(path, kind)}>{t('common.continue')}</button>
    <button className="btn-danger" disabled={repo.busy.length > 0} onClick={() => void app.commands.abortOperation(path, kind)}>{t('common.abort')}</button>
  </div>;
}

const KINDS = ['UU', 'AA', 'DD', 'DU', 'UD', 'AU', 'UA'];

function Conflicts({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const label = (key: string) => t('tabs.changes.' + key);
  return <ConflictResolver files={repo.conflicts}
    onResolve={(file, strategy, content) => app.commands.resolveConflict(path, file, strategy, content)}
    onOpenTool={file => void app.commands.openInMergeTool(path, file)}
    labels={{
      conflicts: label('conflicts'), conflictsHint: label(repo.rebase?.in_progress ? 'conflictsHintRebase' : 'conflictsHint'),
      kind: xy => KINDS.includes(xy) ? label('conflictKinds.' + xy) : xy,
      openInTool: label('openInTool'), openInToolTitle: label('openInToolTitle'), stage: label('stageResolved'), stageResolvedTitle: label('stageResolvedTitle'),
      ours: label('ours'), oursTitle: label('oursTitle'), theirs: label('theirs'), theirsTitle: label('theirsTitle'),
      manualEdit: label('manualEdit'), manualEditTitle: label('manualEditTitle'), delete: t('common.delete'), deleteTitle: label('deleteTitle'),
      cancel: t('common.cancel'), save: t('common.save'), editTitle: file => t('conflictModal.title', { path: file }), editHint: t('conflictModal.hint'),
    }}/>;
}

function ViewToggle({ path, mode }: { path: string; mode: 'path' | 'tree' }) {
  const { app, t } = useApp();
  return <div className="segment">{(['path', 'tree'] as const).map(value => <button key={value} className={'seg-btn' + (mode === value ? ' active' : '')} aria-pressed={mode === value}
    onClick={() => app.workspace.setViewMode(path, value)}>{t(value === 'path' ? 'tabs.changes.viewPath' : 'tabs.changes.viewTree')}</button>)}</div>;
}

function useFolders(): [Set<string>, (path: string) => void] {
  const [closed, setClosed] = useState(new Set<string>());
  return [closed, path => setClosed(current => {
    const next = new Set(current);
    if (!next.delete(path)) next.add(path);
    return next;
  })];
}

function Changes({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const { commands, drafts, workspace } = app;
  const { draft, writing, replaced } = useStore(drafts.store, () => drafts.get(path));
  const ai = useAppState(state => state.ai);
  const [collapsed, toggleFolder] = useFolders();
  const { all, unstaged, staged } = splitChanges(repo.status);
  return <div id="rp-changes">
    <header className="pane-head">
      <span className="pane-title">{repo.status?.branch ? t('tabs.changes.headerOnBranch', { n: all.length, branch: repo.status.branch }) : t('tabs.changes.headerNoBranch', { n: all.length })}</span>
      <ViewToggle path={path} mode={repo.viewMode}/>
    </header>
    <div id="changes-list">
      {repo.status && <ChangesList unstaged={unstaged} staged={staged} viewMode={repo.viewMode} collapsed={collapsed} selected={repo.changedFile} t={t}
        onToggleFolder={toggleFolder}
        onSelect={(entry, side) => {
          const open = repo.changedFile?.path === entry.path && repo.changedFile.side === side;
          workspace.update(path, { changedFile: open ? null : { path: entry.path, side } });
        }}
        onStage={paths => void commands.stage(path, paths)} onUnstage={paths => void commands.unstage(path, paths)} onDiscard={entries => void commands.discard(path, entries)}
        onContext={(entry, side, x, y) => openMenu(x, y, commands.changeMenu(path, entry, side))}/>}
    </div>
    <CommitComposer t={t} draft={draft} staged={staged.length} unstaged={unstaged.filter(entry => entry.kind !== 'conflicted').length} 
      ai={ai} writing={writing !== null} canUndo={replaced !== null} onDraft={patch => drafts.change(path, patch.amend ? { ...patch, head: repo.status?.head_oid ?? undefined } : patch)}
      onCommit={() => commands.commit(path)}
      onStageAll={() => commands.stage(path, unstaged.filter(entry => entry.kind !== 'conflicted').map(entry => entry.path))}
      onWrite={scope => void commands.writeMessage(path, scope)} onStopWriting={() => drafts.stopWriting(path)}
      onUndoWriting={() => drafts.undoWriting(path)} onSetUpAi={() => app.store.set({ settingsTab: 'ai' })} onLoadHead={() => commands.headMessage(path)}/>
  </div>;
}

function Commit({ path, repo, row }: { path: string; repo: RepoState; row: GraphRow }) {
  const { app, avatars, t } = useApp();
  const { commands, workspace } = app;
  const { invoke } = app.backend;
  const { oid } = row;
  const showAvatars = useAppState(state => state.ui?.display.graph_avatars ?? false); // no request nobody may want
  const [collapsed, toggleFolder] = useFolders();
  const message = useAsync(() => invoke<string>('commit_message', { path, oid }), [path, oid]);
  const files = useAsync(() => Promise.all([
    invoke<FileStatus[]>('commit_file_statuses', { path, oid }), invoke<string[]>('commit_files', { path, oid }),
  ]), [path, oid]);
  useSyncExternalStore(avatars.subscribe, avatars.getVersion);
  const [statuses, names] = files.data ?? [[], []];
  const count = (letters: string) => statuses.filter(file => letters.includes(file.status)).length;
  const counts = ([['MCT', 'countModified'], ['A', 'countAdded'], ['D', 'countDeleted'], ['R', 'countRenamed']] as const)
    .flatMap(([letters, key]) => count(letters) ? [t('tabs.commits.' + key, { n: count(letters) })] : []);
  const dirty = splitChanges(repo.status).all.length;

  return <div id="rp-detail">
    <header className="pane-head">
      <button className="icon-btn" title={t('tabs.commits.backToChanges')} aria-label={t('tabs.commits.backToChanges')} onClick={() => workspace.select(path, { kind: 'wip' })}><Icon name="back"/></button>
      <button className="oid" title={t('menu.copyId')} onClick={() => commands.copy(oid)}>{oid.slice(0, 7)}</button>
      <span className="spacer"/>
      <button title={t('tabs.commits.explainTitle')} onClick={() => void commands.explain(path, `commit:${oid}`, `${oid.slice(0, 7)} ${row.subject}`)}>{t('tabs.commits.explain')}</button>
      <button className="icon-btn" title={t('common.actions')} aria-label={t('common.actions')} onClick={event => {
        const box = event.currentTarget.getBoundingClientRect();
        openMenu(box.left, box.bottom + 4, commands.commitMenu(path, row), { anchor: event.currentTarget });
      }}><Icon name="more"/></button>
    </header>
    {dirty > 0 && <button id="rp-banner" onClick={() => workspace.select(path, { kind: 'wip' })}>{t('tabs.changes.bannerDirty', { n: dirty })}<span>{t('tabs.changes.viewChange')}</span></button>}
    <div id="rp-detail-scroll">
      <CommitDetail row={row} message={message.data ?? row.subject} counts={files.error ?? (files.data ? counts.join(' · ') || t('tabs.commits.noFiles') : t('common.loading'))}
        avatarUrl={showAvatars ? avatars.get(row.author_email)?.url ?? null : null} authored={t('tabs.commits.authored') + ' ' + app.formatTime(row.author_time)}
        statuses={statuses} files={names} selectedFile={repo.commitFile} viewMode={repo.viewMode} collapsed={collapsed} onToggleFolder={toggleFolder}
        toggle={<ViewToggle path={path} mode={repo.viewMode}/>}
        onSelect={file => workspace.update(path, { commitFile: repo.commitFile === file ? null : file })}
        onParent={parent => { if (!workspace.selectCommit(path, parent)) app.notify(t('tabs.commits.blameJumpMissing')); }}/>
    </div>
  </div>;
}
