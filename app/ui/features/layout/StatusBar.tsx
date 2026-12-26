import { useEffect, useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { useStore } from '../../app/store';
import { Icon } from '../../shared/Icon';
import { openShortcuts } from '../overlays/overlays';

/** How fresh the remote branches are. Pressing it fetches, and that fetch may
 * ask for the password a background one had to do without. */
function LastFetch({ path }: { path: string }) {
  const { app, t } = useApp();
  const fetched = useAppState(state => state.fetched[path]);
  const [, retell] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => retell(current => current + 1), 30_000);
    return () => clearInterval(timer);
  }, []);
  if (!fetched) return null;
  const failed = fetched.error !== null;
  return <button className={'status-button' + (failed ? ' warn' : '')} title={(failed ? fetched.error + '\n' : '') + t('statusbar.fetchNow')} onClick={() => void app.commands.fetch(path)}>
    <Icon name="fetch"/>{failed ? t('statusbar.fetchFailed') : t('statusbar.fetched', { time: app.formatTime(fetched.at / 1000) })}</button>;
}

/** What git is doing now and what it last said. */
export function StatusBar() {
  const { app, t } = useApp();
  const active = useStore(app.workspace.store, state => state.active);
  const repo = useStore(app.workspace.store, state => state.active === null ? undefined : state.repos[state.active]);
  const [first, ...waiting] = repo?.queue ?? [];
  const busy = first ?? repo?.busy[0]; // the oldest may only be reading what it changed
  const log = useStore(app.workspace.store, state => state.log);
  const { outputOpen, about, update, downloading, settingsTab } = useAppState(state => state);
  return <>
    {outputOpen && log && <section id="output-panel" aria-label={t('statusbar.output')}>
      <header className="pane-head"><span className={'pane-title' + (log.failed ? ' failed' : '')}>{log.title}</span>
        <button className="icon-btn" title={t('common.close')} aria-label={t('common.close')} onClick={() => app.store.set({ outputOpen: false })}><Icon name="cross"/></button></header>
      <pre>{log.output || t('statusbar.noOutput')}</pre>
    </section>}
    <footer id="statusbar">
      {busy ? <span className="status-busy"><span className="spinner"/>{busy}…{waiting.length > 0 && <span className="hint">{t('statusbar.waiting', { titles: [...new Set(waiting)].join(', ') })}</span>}</span> : active && settingsTab === null && <span className="status-path" title={active}>{active}</span>}
      <span className="spacer"/>
      {active && settingsTab === null && <LastFetch path={active}/>}
      {log && <button className={'status-button' + (log.failed ? ' failed' : '')} aria-expanded={outputOpen} title={log.title} onClick={() => app.store.set({ outputOpen: !outputOpen })}>
        <Icon name={log.failed ? 'cross' : 'terminal'}/>{t(log.failed ? 'statusbar.lastFailed' : 'statusbar.output')}</button>}
      <button className="status-button" title={t('shortcuts.title')} onClick={() => openShortcuts(t)}>{t('statusbar.shortcuts')}</button>
      {update && <button className="status-button update" disabled={downloading !== null} onClick={() => void app.installUpdate()}>
        {downloading !== null ? t('settings.general.downloading', { percent: downloading }) : t('settings.general.updateAvailableShort', { version: update.version })}</button>}
      <button className="status-button" title={t('about.title')} onClick={app.showAbout}>{about ? 'v' + about.version : t('about.title')}</button>
    </footer>
  </>;
}
