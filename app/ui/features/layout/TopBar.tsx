import { useEffect, useRef } from 'react';
import { changeCount } from '../../app/changes';
import { useApp, useAppState } from '../../app/context';
import { useStore } from '../../app/store';
import { familyOf, stepGap } from '../../app/workspace';
import { Icon } from '../../shared/Icon';
import { NoticeBell } from '../notices/NoticeBell';
import { openMenu } from '../overlays/overlays';
import { ProfileSwitcher } from '../profiles/ProfileSwitcher';
import { repoName } from '../repositories/library';
import { IconButton } from '../sidebar/parts';
import { useTabDrag } from './useTabDrag';

/** Whose workspace this is, its open repositories, and app-wide actions. */
export function TopBar() {
  const { app, t } = useApp();
  const { workspace, commands } = app;
  const { tabs, active: open, repos, revealTab } = useStore(workspace.store, state => state);
  const settings = useAppState(state => state.settingsTab !== null);
  // Settings belong to the profile, so no repository is highlighted there.
  const active = settings ? undefined : open;
  const focusMode = useAppState(state => state.focusMode);
  const favorites = useAppState(state => state.library.favorites);
  const strip = useRef<HTMLDivElement>(null);
  const { drag, placeGhost, startDrag } = useTabDrag(app, strip);
  const dragged = drag ? familyOf(tabs, drag.path) : [];
  useEffect(() => { strip.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }, [active, tabs.length]);
  useEffect(() => { if (revealTab) strip.current?.querySelector(`[data-path="${CSS.escape(revealTab.path)}"]`)?.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }, [revealTab]);

  const show = (path: string) => { app.store.set({ focusMode: false, settingsTab: null }); void workspace.open(path); };
  const tabMenu = (path: string) => {
    const favorite = favorites.includes(path);
    return [
      { label: t('menu.setAlias'), onPick: () => void commands.setAlias(path) },
      { label: t(favorite ? 'mgmt.unstarTitle' : 'mgmt.starTitle'), onPick: () => void app.setFavorite(path, !favorite) },
      { label: t('repoHeader.openExplorer'), onPick: () => commands.openExternally(path, 'explorer') },
      { label: t('menu.copyPath'), onPick: () => commands.copy(path) },
      { label: t('mgmt.fetchAll'), sep: true, hidden: tabs.length < 2, onPick: () => void commands.bulk('fetch') },
      { label: t('mgmt.pullAll'), hidden: tabs.length < 2, onPick: () => void commands.bulk('pull') },
      { label: t('menu.moveTabLeft'), sep: true, hidden: tabs.length < 2, disabled: stepGap(tabs, path, true) === null, onPick: () => workspace.stepTab(path, true) },
      { label: t('menu.moveTabRight'), hidden: tabs.length < 2, disabled: stepGap(tabs, path, false) === null, onPick: () => workspace.stepTab(path, false) },
      { label: t('menu.closeTab'), sep: true, onPick: () => void workspace.close(path) },
      { label: t('menu.closeOtherTabs'), hidden: tabs.length < 2, onPick: () => void workspace.closeOthers(path) },
    ];
  };

  return <header id="topbar">
    <ProfileSwitcher/>
    <button className={'home-tab icon-btn' + (active === null ? ' active' : '')} title={t('welcome.heading')} aria-label={t('welcome.heading')} onClick={() => { app.store.set({ settingsTab: null }); workspace.goHome(); }}><Icon name="home"/></button>
    <div id="repo-tabs" role="tablist" aria-label={t('welcome.heading')} ref={strip} className={drag ? 'dragging' : undefined} onWheel={event => { if (!event.deltaX) event.currentTarget.scrollLeft += event.deltaY; }}>
      {tabs.map(({ path, alias, parent }) => {
        const repo = repos[path];
        const under = !!parent && !!repos[parent];
        const changes = changeCount(repo?.status ?? null);
        const twin = tabs.some(other => other.path !== path && (other.alias || repoName(other.path)) === (alias || repoName(path)));
        return <div key={path} data-path={path} role="tab" tabIndex={0} aria-selected={path === active} title={under ? t('repoTabs.submoduleOf', { name: workspace.label(parent) }) + '\n' + path : path}
          className={'repo-tab' + (under ? ' submodule' : '') + (path === active ? ' active' : '') + (dragged.includes(path) ? ' dragged' : '')}
          onClick={() => show(path)} onAuxClick={event => { if (event.button === 1) void workspace.close(path); }}
          onKeyDown={event => {
            if (event.target !== event.currentTarget) return;
            if (event.key === 'Enter' || event.key === ' ') show(path);
            else if (event.key === 'Delete') void workspace.close(path);
            else if (event.key === 'ArrowRight') (event.currentTarget.nextElementSibling as HTMLElement | null)?.focus();
            else if (event.key === 'ArrowLeft') (event.currentTarget.previousElementSibling as HTMLElement | null)?.focus();
            else return;
            event.preventDefault();
          }}
          onContextMenu={event => { event.preventDefault(); openMenu(event.clientX, event.clientY, tabMenu(path)); }}
          onPointerDown={event => startDrag(event, path)}>
          {under && <Icon name="submodule"/>}
          <span className="repo-tab-name">{alias || repoName(path)}{twin && <span className="hint"> {repoName(path.replace(/[\\/]+[^\\/]+[\\/]*$/, ''))}</span>}</span>
          {repo?.busy.length ? <span className="spinner" title={repo.busy[0]}/> : changes > 0 && <span className="repo-tab-changes" title={t('repoTabs.nChanges', { n: changes })}>{changes}</span>}
          <button className="repo-tab-close" tabIndex={-1} title={t('repoTabs.closeTitle')} aria-label={t('repoTabs.closeTitle')} onClick={event => { event.stopPropagation(); void workspace.close(path); }}><Icon name="cross"/></button>
        </div>;
      })}
    </div>
    {typeof drag?.line === 'number' && <div className="tab-line" style={{ left: drag.line }} aria-hidden="true"/>}
    {drag && <div className="tab-ghost" ref={placeGhost} aria-hidden="true">{workspace.label(drag.path)}</div>}
    <IconButton icon="plus" label={t('repoDialog.open')} onClick={() => app.store.set({ repoDialog: 'find' })}/>
    <span className="spacer"/>
    <button className="tool" title={t('tabs.focusTitle')} aria-pressed={focusMode && !settings} disabled={!tabs.length} onClick={() => app.store.set({ focusMode: settings || !focusMode, settingsTab: null })}><Icon name="focus"/><span className="tool-label">{t('tabLabels.focus')}</span></button>
    <NoticeBell/>
    <button className="icon-btn" title={t('repoHeader.settingsTitle')} aria-label={t('repoHeader.settingsTitle')} aria-pressed={settings} onClick={() => app.store.set({ settingsTab: settings ? null : 'general' })}><Icon name="sliders"/></button>
  </header>;
}
