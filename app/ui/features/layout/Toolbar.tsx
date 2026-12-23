import { useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { useStore } from '../../app/store';
import type { RepoState } from '../../app/workspace';
import { Icon, type IconName } from '../../shared/Icon';
import { openMenuBelow } from '../sidebar/parts';

export function Toolbar({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const { commands } = app;
  const terminalOpen = useAppState(state => state.terminalOpen);
  const editors = useAppState(state => state.ui?.editor_profiles) ?? [];
  const [menu, setMenu] = useState(false);
  const { status } = repo;
  const parent = useStore(app.workspace.store, state => state.tabs.find(tab => tab.path === path)?.parent);
  const isUnder = useStore(app.workspace.store, state => !!parent && !!state.repos[parent]);
  const running = (key: string) => repo.busy.includes(t(key));
  const tool = (icon: IconName, key: string, title: string, run: () => unknown, options: { badge?: number; disabled?: boolean } = {}) =>
    <button className="tool" title={title} disabled={options.disabled || running(key)} aria-busy={running(key)} onClick={() => void run()}>
      <Icon name={icon}/><span className="tool-label">{t(key)}</span>{!!options.badge && <span className="tool-badge">{options.badge}</span>}
    </button>;
  const noRemote = repo.remotes?.length === 0;
  const lastStash = repo.stashes?.[0];

  function openMore(anchor: HTMLElement) {
    if (menu) return;
    setMenu(true);
    openMenuBelow(anchor, [
      { label: t('repoHeader.openEditor'), onPick: () => commands.openExternally(path, 'editor') },
      ...editors.filter(editor => editor.name.trim()).map(editor => ({ label: t('repoHeader.openInNamedEditor', { name: editor.name }), onPick: () => commands.openExternally(path, 'editor', editor.name) })),
      { label: t('repoHeader.openTerminal'), onPick: () => commands.openExternally(path, 'terminal') },
      { label: t('repoHeader.openExplorer'), onPick: () => commands.openExternally(path, 'explorer') },
      { label: t('menu.copyPath'), onPick: () => commands.copy(path) },
      { label: t('repoHeader.reflogMenu'), sep: true, onPick: () => app.store.set({ reflogOpen: true }) },
      { label: t('menu.applyPatch'), onPick: () => void commands.applyPatch(path) },
      { label: t('repoHeader.refresh'), onPick: () => void app.workspace.refresh(path) },
    ], () => setMenu(false));
  }

  return <header id="toolbar">
    {parent && isUnder && <button id="parent-repo" className="btn-ghost" title={t('repoTabs.backTo', { name: app.workspace.label(parent) })} onClick={() => void app.workspace.close(path)}>
      <Icon name="back"/><span>{app.workspace.label(parent)}</span></button>}
    <div id="branch-state" title={status?.upstream ? t('repoHeader.aheadBehind', { ahead: status.ahead, behind: status.behind, upstream: status.upstream }) : t('branches.noUpstream')}>
      <Icon name="branch"/>
      <strong>{status ? status.branch ?? t('repoHeader.detached') : t('common.loading')}</strong>
      <span className="hint">{status && (status.upstream ?? t('branches.noUpstream'))}</span>
    </div>
    <span className="spacer"/>
    {tool('fetch', 'repoHeader.fetch', t(noRemote ? 'toasts.noRemote' : 'repoHeader.fetchTitle'), () => commands.fetch(path), { disabled: noRemote })}
    {tool('pull', 'repoHeader.pull', t('repoHeader.pullTitle'), () => commands.pull(path), { badge: status?.behind, disabled: !status?.upstream })}
    {tool('push', 'repoHeader.push', t(status?.upstream ? 'repoHeader.pushTitle' : 'repoHeader.publishTitle'), () => commands.push(path), { badge: status?.ahead, disabled: noRemote || !status?.branch })}
    <span className="tool-separator"/>
    {tool('branch', 'repoHeader.branch', t('modal.createBranch'), () => commands.createBranch(path))}
    {tool('stash', 'tabs.changes.stash', t('modal.stashHint'), () => commands.stash(path), { disabled: !status?.entries.length })}
    {tool('unstash', 'tabs.changes.stashPop', lastStash ? lastStash.subject : t('empty.stashTitle'), () => commands.applyStash(path, lastStash!, true), { disabled: !lastStash })}
    <span className="tool-separator"/>
    <button className="tool" title={t('repoHeader.terminalTitle')} aria-pressed={terminalOpen} onClick={() => app.store.set({ terminalOpen: !terminalOpen })}>
      <Icon name="terminal"/><span className="tool-label">{t('repoHeader.terminal')}</span></button>
    <button className="tool" title={t('common.actions')} aria-label={t('common.actions')} aria-haspopup="menu" onClick={event => openMore(event.currentTarget)}><Icon name="more"/></button>
  </header>;
}
