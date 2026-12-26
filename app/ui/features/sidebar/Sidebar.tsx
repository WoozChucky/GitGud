import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { useApp, useAppState } from '../../app/context';
import type { Branch, RemoteBranch } from '../../app/types';
import { uiState } from '../../app/ui-state';
import type { RepoState } from '../../app/workspace';
import { EmptyState } from '../../shared/EmptyState';
import { Icon, type IconName } from '../../shared/Icon';
import { PROVIDERS } from '../../shared/providers';
import type { HostStatus } from '../../shared/repoItems';
import { useAsync } from '../../shared/useAsync';
import { IssuesPanel } from '../issues/IssuesPanel';
import { PullsPanel } from '../pull-requests/PullsPanel';
import { repoName } from '../repositories/library';
import { TrackerPanel } from '../trackers/TrackerPanel';
import { Row, Section, type Action } from './parts';
import { allItems, buildFolders, countItems, type Folder } from './tree';
import './sidebar.css';

/** Followed by the repository's path; without one, how a new repository starts. */
const OPEN_KEY = 'gg.sections', FOLDERS_KEY = 'gg.folders.';
function readSet(key: string, fallback: Iterable<string>): Set<string> {
  const saved = uiState.get(key);
  return new Set(Array.isArray(saved) ? saved : fallback);
}
/** A remembered set of names, toggled one at a time. */
function useNames(key: string, fallback: Iterable<string> = []): [Set<string>, (name: string, on?: boolean) => void] {
  const [names, setNames] = useState(() => readSet(key, fallback));
  return [names, (name, on) => setNames(current => {
    const next = new Set(current);
    if (on ?? !next.has(name)) next.add(name);
    else next.delete(name);
    uiState.set(key, [...next]);
    return next;
  })];
}

let followed: unknown = null;

/** Everything in the current repository besides its history and changes.
 * Selecting a row shows it in the graph; activating it acts on it. */
export function Sidebar({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const { commands, workspace } = app;
  const [query, setQuery] = useState('');
  const [open, toggle] = useNames(`${OPEN_KEY}.${path}`, readSet(OPEN_KEY, ['branches', 'remote', 'stashes']));
  const [closedFolders, toggleFolder] = useNames(FOLDERS_KEY + path);
  const [counts, setCounts] = useState<Record<string, number | null>>({});
  const filter = useRef<HTMLInputElement>(null);
  const trackers = useAppState(state => state.trackers);
  const revision = useAppState(state => state.revision);
  const poll = useAppState(state => state.poll);
  const jump = useAppState(state => state.pullJump);
  const profile = useAppState(state => state.profile);
  const shell = useMemo(() => app.shell(), [app, t, profile]);
  // Reads settings and the origin address; asks no server.
  const host = useAsync(() => shell.invoke<HostStatus>('integrations_status', { profile, path }), [profile, path, revision, repo.remotes?.map(remote => remote.url).join('\0')]).data?.provider;

  useEffect(() => {
    // Once per jump: coming back to this repository must not unfold it again.
    if (jump?.repoPath !== path || jump === followed) return;
    followed = jump;
    toggle('pulls', true);
  }, [jump]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.ctrlKey || !event.altKey || event.key.toLowerCase() !== 'f' || document.querySelector('[role="dialog"]')) return;
      event.preventDefault();
      filter.current?.select();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const text = query.trim().toLowerCase();
  const matches = (...values: Array<string | null>) => !text || values.some(value => value?.toLowerCase().includes(text));
  const reveal = (oid: string) => { if (!workspace.selectCommit(path, oid)) app.notify(t('sidebar.outsideGraph')); };
  const hidden = new Set(repo.hidden);

  const branches = repo.branches?.filter(branch => matches(branch.name)) ?? [];
  const remotes = repo.remoteBranches?.filter(branch => matches(`${branch.remote}/${branch.name}`)) ?? [];
  const stashes = repo.stashes?.filter(stash => matches(stash.subject)) ?? [];
  const tags = repo.tags?.filter(tag => matches(tag.name)) ?? [];
  const worktrees = repo.worktrees?.filter(worktree => matches(worktree.branch, worktree.path)) ?? [];
  const submodules = repo.submodules?.filter(submodule => matches(submodule.path)) ?? [];

  /** While filtering, only sections with matches show, unfolded. */
  function local(id: string, icon: IconName, title: string, found: number, all: number | undefined, rows: ReactNode, empty: string, actions?: Action[]) {
    if (text && !found) return null;
    return <Section id={id} icon={icon} title={title} count={all === undefined ? null : text ? found : all} actions={actions}
      open={!!text || open.has(id)} onToggle={() => toggle(id)}>
      {all === 0 ? <p className="side-empty">{empty}</p> : rows}
    </Section>;
  }

  function branchRow(branch: Branch, depth: number) {
    const isHidden = hidden.has(branch.name);
    return <Row key={branch.name} icon={branch.is_current ? 'check' : 'branch'} label={branch.name.split('/').pop()!} depth={depth}
      title={branch.name + (branch.upstream ? ` ⇄ ${branch.upstream}` : '') + '\n' + branch.subject} current={branch.is_current} dim={isHidden}
      onSelect={() => reveal(branch.oid)} onActivate={() => { if (!branch.is_current) void commands.checkout(path, branch.name); }}
      menu={() => commands.branchMenu(path, branch)}
      actions={branch.is_current ? [] : [{ icon: 'eye', label: t(isHidden ? 'sidebar.showBranch' : 'sidebar.hideBranch'), onClick: () => workspace.setHidden(path, [branch.name], !isHidden) }]}
      badges={<>
        {branch.ahead > 0 && <span className="side-ahead" title={t('sidebar.nAhead', { n: branch.ahead })}>↑{branch.ahead}</span>}
        {branch.behind > 0 && <span className="side-behind" title={t('sidebar.nBehind', { n: branch.behind })}>↓{branch.behind}</span>}
        {!branch.upstream && <span className="side-note" title={t('branches.noUpstreamHint')}>{t('sidebar.localOnly')}</span>}
      </>}/>;
  }
  const remoteRow = (branch: RemoteBranch, depth: number) => <Row key={branch.name} icon="branch" label={branch.name.split('/').pop()!} depth={depth}
    title={`${branch.remote}/${branch.name}\n${branch.subject}`} onSelect={() => reveal(branch.oid)}
    onActivate={() => void commands.checkoutRemote(path, `${branch.remote}/${branch.name}`)} menu={() => commands.remoteBranchMenu(path, branch)}/>;

  function folders<T>(folder: Folder<T>, prefix: string, depth: number, row: (item: T, depth: number) => ReactNode): ReactNode {
    return <>
      {folder.items.map(item => row(item, depth))}
      {folder.folders.map(child => {
        const key = prefix + child.path;
        const expanded = !!text || !closedFolders.has(key);
        return <div role="group" key={'folder:' + key}>
          <Row icon={expanded ? 'down' : 'right'} label={child.name} title={child.path} depth={depth} expanded={expanded} onSelect={() => toggleFolder(key)}
            badges={!expanded && <span className="side-note">{countItems(child)}</span>}
            menu={prefix ? undefined : () => {
              const names = (allItems(child) as unknown as Branch[]).map(branch => branch.name);
              const allHidden = names.every(name => hidden.has(name));
              return [{ label: t(allHidden ? 'sidebar.showFolder' : 'sidebar.hideFolder'), onPick: () => workspace.setHidden(path, names, !allHidden) }];
            }}/>
          {expanded && folders(child, prefix, depth + 1, row)}
        </div>;
      })}
    </>;
  }

  const remoteNames = [...new Set([...(repo.remotes ?? []).map(remote => remote.name), ...remotes.map(branch => branch.remote)])];
  const setCount = (id: string) => (count: number | null) => setCounts(current => current[id] === count ? current : { ...current, [id]: count });
  const network = (id: string, icon: IconName, title: string, panel: ReactNode, actions?: Action[]) => text ? null
    : <Section id={id} icon={icon} title={title} count={counts[id] ?? null} actions={actions} open={open.has(id)} onToggle={() => toggle(id)}>{panel}</Section>;
  const current = repo.branches?.find(branch => branch.is_current);

  return <aside id="sidebar" aria-label={t('sidebar.label')}>
    <div id="sidebar-filter-wrap">
      <Icon name="search"/>
      <input id="sidebar-filter" type="text" ref={filter} placeholder={t('sidebar.filterPlaceholder')} title="Ctrl+Alt+F" spellCheck={false} autoComplete="off"
        value={query} onChange={event => setQuery(event.target.value)}
        onKeyDown={event => { if (event.key === 'Escape') { setQuery(''); event.currentTarget.blur(); } }}/>
      {query && <button className="icon-btn" title={t('sidebar.clearFilter')} aria-label={t('sidebar.clearFilter')} onClick={() => setQuery('')}><Icon name="cross"/></button>}
    </div>
    <div id="sidebar-sections" role="tree">
      {local('branches', 'branch', t('tabLabels.local'), branches.length, repo.branches?.length,
        folders(buildFolders(branches, branch => branch.name), '', 0, branchRow), t('empty.branches'),
        [{ icon: 'plus', label: t('modal.createBranch'), onClick: () => void commands.createBranch(path) }])}
      {local('remote', 'cloud', t('tabLabels.remote'), remotes.length, repo.remotes?.length === 0 ? 0 : repo.remoteBranches?.length || undefined,
        remoteNames.map(name => {
          const own = remotes.filter(branch => branch.remote === name);
          const key = 'remote:' + name, expanded = !!text || !closedFolders.has(key);
          if (text && !own.length) return null;
          const remote = repo.remotes?.find(other => other.name === name);
          return <div role="group" key={name}>
            <Row icon={expanded ? 'down' : 'right'} label={name} title={remote?.url} menu={remote && (() => commands.remoteMenu(path, remote))} expanded={expanded} onSelect={() => toggleFolder(key)}
              badges={<span className="side-note">{own.length}</span>}
              actions={[{ icon: 'fetch', label: t('sidebar.fetchRemote', { name }), onClick: () => void commands.fetch(path, name) }]}/>
            {expanded && folders(buildFolders(own, branch => branch.name), name + ':', 1, remoteRow)}
          </div>;
        }), t('empty.remotesHint'),
        [{ icon: 'plus', label: t('modal.addRemote'), onClick: () => void commands.addRemote(path) }])}
      {local('stashes', 'stash', t('tabLabels.stashes'), stashes.length, repo.stashes?.length,
        stashes.map(stash => <Row key={stash.oid} icon="stash" label={stash.subject.replace(/^(?:WIP on|On) [^:]+: /, '')} title={`${stash.index} — ${stash.subject}`}
          menu={() => commands.stashMenu(path, stash)}
          actions={[{ icon: 'unstash', label: t('menu.stashPop'), onClick: () => void commands.applyStash(path, stash, true) }]}/>), t('empty.stashHint'),
        [{ icon: 'plus', label: t('modal.stash'), disabled: !repo.status?.entries.length, onClick: () => void commands.stash(path) }])}
      {local('tags', 'tag', t('tabLabels.tags'), tags.length, repo.tags?.length,
        tags.map(tag => <Row key={tag.name} icon="tag" label={tag.name} title={`${tag.name}\n${tag.subject}\n${tag.date}`}
          onSelect={() => reveal(tag.oid)} onActivate={() => void commands.checkout(path, tag.name)} menu={() => commands.tagMenu(path, tag)}/>), t('empty.tagsHint'),
        [{ icon: 'push', label: t('tabs.tags.pushAllTitle'), disabled: !repo.tags?.length || !repo.remotes?.length, onClick: () => void commands.pushTags(path) },
          { icon: 'plus', label: t('modal.createTag'), onClick: () => void commands.createTag(path) }])}
      {local('worktrees', 'worktree', t('tabLabels.worktrees'), worktrees.length, repo.worktrees?.length,
        worktrees.map(worktree => <Row key={worktree.path} icon="worktree" label={worktree.branch ?? t('tabs.worktrees.detached')} title={worktree.path}
          current={samePath(worktree.path, path)} dim={!!worktree.prunable} onActivate={() => void app.openRepo(worktree.path)} menu={() => commands.worktreeMenu(path, worktree)}
          badges={<span className="side-note">{worktree.prunable ? t('tabs.worktrees.stale') : worktree.is_main ? t('tabs.worktrees.mainBadge') : repoName(worktree.path)}</span>}/>), t('empty.worktreesHint'),
        [{ icon: 'plus', label: t('modal.addWorktree'), onClick: () => void commands.addWorktree(path) }])}
      {!!repo.submodules?.length && local('submodules', 'submodule', t('tabLabels.submodules'), submodules.length, repo.submodules.length,
        submodules.map(submodule => <Row key={submodule.path} icon="submodule" label={submodule.path} title={`${submodule.path}\n${submodule.describe ?? submodule.oid}`}
          onActivate={() => void commands.openSubmodule(path, submodule)}
          menu={() => [
            { label: t('menu.openSubmodule'), onPick: () => void commands.openSubmodule(path, submodule) },
            { label: t('menu.updateSubmodule'), sep: true, onPick: () => void commands.updateSubmodules(path, submodule.path) },
            { label: t('menu.updateSubmoduleRemote'), onPick: () => void commands.updateSubmodules(path, submodule.path, true) },
            { label: t('menu.copyPath'), sep: true, onPick: () => commands.copy(submodule.path) },
          ]}
          badges={submodule.state !== 'in-sync' && <span className={'side-note ' + submodule.state}>{t({
            uninitialized: 'tabs.submodules.badgeUninitialized', modified: 'tabs.submodules.badgeModified', conflicted: 'tabs.submodules.badgeConflict',
          }[submodule.state])}</span>}/>), '',
        [{ icon: 'fetch', label: t('tabs.submodules.updateAllTitle'), onClick: () => void commands.updateSubmodules(path, null) }])}
      {network('pulls', 'pulls', t('tabLabels.pulls'), <PullsPanel shell={shell} repoPath={path} active={open.has('pulls')} revision={revision} poll={poll} jump={jump} onCount={setCount('pulls')}/>,
        [{ icon: 'plus', label: current ? t('menu.pushAndPr', { name: current.name }) : t('menu.openPullRequest'), disabled: !current || !repo.remotes?.length, onClick: () => void commands.pushForReview(path, current!) }])}
      {host && PROVIDERS[host].hasIssues && network('issues', 'ring', host === 'azure-devops' ? t('tabs.issues.workItems') : t('tabs.issues.title', { host: PROVIDERS[host].name }),
        <IssuesPanel shell={shell} repoPath={path} active={open.has('issues')} revision={revision} poll={poll} onCount={setCount('issues')}
          onCreateBranch={name => void commands.createBranch(path, undefined, name)}/>)}
      {(['jira', 'trello'] as const).map(tracker => trackers[tracker] && <div key={tracker}>{network(tracker, tracker, t('tabLabels.' + tracker),
        <TrackerPanel tracker={tracker} shell={shell} active={open.has(tracker)} revision={revision} onCount={setCount(tracker)}/>)}</div>)}
      {text && ![branches, remotes, stashes, tags, worktrees, submodules].some(list => list.length) &&
        <EmptyState icon="search" title={t('empty.filterTitle')} hint={t('empty.filterHint')} compact/>}
      {!text && !trackers.jira && !trackers.trello &&
        <button id="connect-tracker" className="btn-ghost" onClick={() => app.store.set({ settingsTab: 'integrations' })}><Icon name="plug"/>{t('sidebar.connectTracker')}</button>}
    </div>
  </aside>;
}

function samePath(a: string, b: string): boolean {
  const normal = (path: string) => path.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
  return normal(a) === normal(b);
}
