import { splitChanges } from '../../app/changes';
import { useApp, useAppState, useRepo } from '../../app/context';
import { EmptyState } from '../../shared/EmptyState';
import { Guard } from '../../shared/Guard';
import { CommitDiff } from '../diff/CommitDiff';
import { WorkingDiff } from '../diff/WorkingDiff';
import { CommitGraph } from '../graph/CommitGraph';
import { openMenu } from '../overlays/overlays';
import { Reflog } from '../reflog/Reflog';
import { Sidebar } from '../sidebar/Sidebar';
import { TerminalDrawer } from '../terminal/TerminalDrawer';
import { RightPane } from './RightPane';
import { Splitter, usePaneSize } from './Splitter';
import { Toolbar } from './Toolbar';

export function RepoView({ path }: { path: string }) {
  const { app, terminals, t } = useApp();
  const repo = useRepo(path);
  const terminalOpen = useAppState(state => state.terminalOpen);
  const reflogOpen = useAppState(state => state.reflogOpen);
  const left = usePaneSize('gg.split.l', 260, 180, 480), right = usePaneSize('gg.split.r', 420, 300, 720);
  if (!repo) return null;
  return <div id="repo-view">
    <div className="pane" style={{ width: left.size }}><Guard shows={path} t={t}><Sidebar key={path} path={path} repo={repo}/></Guard></div>
    <Splitter pane={left} side="left" label={t('repoHeader.resizeLeft')}/>
    <div id="center-pane">
      <Toolbar path={path} repo={repo}/>
      <Guard shows={path} t={t}><Center path={path}/></Guard>
      {terminalOpen && <TerminalDrawer sessions={terminals} path={path} name={app.workspace.label(path)} t={t} onHide={() => app.store.set({ terminalOpen: false })}/>}
    </div>
    <Splitter pane={right} side="right" label={t('repoHeader.resizeRight')}/>
    <div className="pane" style={{ width: right.size }}><Guard shows={path} t={t}><RightPane path={path} repo={repo}/></Guard></div>
    {reflogOpen && <Reflog path={path} repo={repo}/>}
  </div>;
}

/** The graph stays mounted under an open file, keeping its scroll position. */
function Center({ path }: { path: string }) {
  const { app, avatars, t } = useApp();
  const repo = useRepo(path)!;
  const showAvatars = useAppState(state => state.ui?.display.graph_avatars ?? false); // no request nobody may want
  const { workspace, commands } = app;
  const { selection, commitFile, changedFile, feed } = repo;
  const { all, unstaged, staged } = splitChanges(repo.status);
  const entry = changedFile && (changedFile.side === 'staged' ? staged : unstaged).find(other => other.path === changedFile.path);
  const surface = selection.kind === 'commit' && commitFile
    ? <CommitDiff invoke={app.backend.invoke} path={path} oid={selection.row.oid} file={commitFile} t={t} formatTime={app.formatTime}
        onClose={() => workspace.update(path, { commitFile: null })}
        onJump={oid => { if (!workspace.selectCommit(path, oid)) app.notify(t('tabs.commits.blameJumpMissing')); }}/>
    : changedFile && entry
      ? <WorkingDiff invoke={app.backend.invoke} path={path} entry={entry} side={changedFile.side} revision={repo.status} busy={repo.busy.length > 0} t={t}
          onClose={() => workspace.update(path, { changedFile: null })}
          onToggleFile={() => void (changedFile.side === 'staged' ? commands.unstage(path, [entry.path]) : commands.stage(path, [entry.path]))}
          onHunk={(index, hunk) => commands.applyHunk(path, changedFile, index, hunk)}/>
      : null;
  if (!feed) return repo.error !== null ? <EmptyState icon="cross" title={t('empty.loadFailed')} hint={repo.error} action={{ label: t('repoHeader.refresh'), onClick: () => void workspace.refresh(path) }}/>
    : <p className="center-loading"><span className="spinner"/>{t('common.loading')}</p>;
  return <>
    {repo.error !== null && <p className="center-error" role="alert">{repo.error}</p>}
    <div className="center-graph" hidden={surface !== null}>
      <CommitGraph feed={feed} changes={all.length} selected={selection.kind === 'commit' ? selection.row.oid : null} avatars={showAvatars ? avatars : null}
        loadingMore={repo.loadingMore} reveal={repo.reveal} t={t} formatTime={app.formatTime}
        onLoadMore={() => void workspace.loadMore(path)} onSelect={row => workspace.select(path, { kind: 'commit', row })} onSelectChanges={() => workspace.select(path, { kind: 'wip' })}
        onCommitMenu={(row, x, y) => openMenu(x, y, commands.commitMenu(path, row))}
        onRefMenu={(ref, row, x, y) => {
          const branch = ref.kind === 'branch' && repo.branches?.find(other => other.name === ref.name);
          const remote = ref.kind === 'remote' && repo.remoteBranches?.find(other => `${other.remote}/${other.name}` === ref.name);
          const tag = ref.kind === 'tag' && repo.tags?.find(other => other.name === ref.name);
          openMenu(x, y, branch ? commands.branchMenu(path, branch) : remote ? commands.remoteBranchMenu(path, remote) : tag ? commands.tagMenu(path, tag) : commands.commitMenu(path, row));
        }}
        onRefCheckout={ref => void commands.checkoutRef(path, ref)}
        onDrop={(source, target, x, y) => {
          const items = commands.dropMenu(path, source, target);
          if (items) openMenu(x, y, items);
        }}/>
    </div>
    {surface}
  </>;
}
