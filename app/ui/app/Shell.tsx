import { useEffect, useMemo } from 'react';
import { GitPrompts } from '../features/git-prompts/GitPrompts';
import type { GitPromptBridge } from '../features/git-prompts/useSessionQueue';
import { RepoView } from '../features/layout/RepoView';
import { StatusBar } from '../features/layout/StatusBar';
import { TopBar } from '../features/layout/TopBar';
import { NativeOffer } from '../features/overlays/NativeOffer';
import { openShortcuts, overlayOpen } from '../features/overlays/overlays';
import { FocusFeed } from '../features/pull-requests/FocusFeed';
import { RepoDialog } from '../features/repositories/RepoDialog';
import { Welcome } from '../features/repositories/Welcome';
import { SettingsView } from '../features/settings/SettingsView';
import { Guard } from '../shared/Guard';
import { useApp, useAppState } from './context';
import { useStore } from './store';
import '../features/layout/layout.css';

const isField = (target: EventTarget | null) =>
  target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));

export function Shell() {
  const { app, terminals, t } = useApp();
  const { workspace } = app;
  const { ready, settingsTab, repoDialog, focusMode, revision, poll, profile } = useAppState(state => state);
  const { tabs, active } = useStore(workspace.store, state => state);
  const shell = useMemo(() => app.shell(), [app, t, profile]);
  const bridge = useMemo<GitPromptBridge>(() => ({
    invoke: app.backend.invoke, onError: message => app.notify(message, true),
    listen: <T,>(event: string, handler: (event: { payload: T }) => void) => app.backend.listen<T>(event, payload => handler({ payload })),
  }), [app]);

  useEffect(() => terminals.endAllExcept(tabs.map(tab => tab.path)), [tabs]);

  useEffect(() => {
    let focused: number | null = null;
    const onFocus = () => {
      const { active: path } = workspace.store.get();
      // The window and the page in it both get the focus, one after the other.
      // What was done elsewhere was done before the first of them.
      const now = performance.now();
      if (focused === null || now - focused > 1000) focused = now;
      if (path) void workspace.refresh(path, 'all', focused - 1);
    };
    const onBlur = () => { focused = null; };
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || overlayOpen()) return;
      const inTerminal = event.target instanceof Element && event.target.closest('#terminal-panel') !== null;
      const { settingsTab: settings, library, terminalOpen } = app.store.get();
      if (event.ctrlKey && !event.altKey && event.code === 'Backquote' && !settings && workspace.store.get().active) {
        app.store.set({ terminalOpen: !terminalOpen });
      } else if (event.ctrlKey && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'o' && !inTerminal) {
        app.store.set({ repoDialog: 'find' });
      } else if (event.ctrlKey && event.key === 'Tab' && !settings) {
        const { tabs: open, active: path } = workspace.store.get();
        if (open.length < 2) return;
        const index = open.findIndex(tab => tab.path === path);
        void workspace.open(open[(index + (event.shiftKey ? open.length - 1 : 1)) % open.length].path);
      } else if (event.ctrlKey && event.shiftKey && !event.altKey && (event.key === 'PageUp' || event.key === 'PageDown') && !inTerminal) {
        // The tab that shows the keyboard, else the one that is highlighted.
        const focused = document.activeElement?.closest<HTMLElement>('.repo-tab:focus-visible')?.dataset.path;
        const path = focused ?? (settings ? null : workspace.store.get().active);
        if (!path) return;
        workspace.stepTab(path, event.key === 'PageUp');
      } else if (event.key === 'BrowserBack' || event.key === 'BrowserForward') {
        if (event.key === 'BrowserBack') app.history.back(); else app.history.forward();
      } else if (isField(event.target)) {
        return;
      } else if (event.altKey && !event.ctrlKey && !event.shiftKey && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
        if (event.key === 'ArrowLeft') app.history.back(); else app.history.forward();
      } else if (settings) {
        return;
      } else if (event.altKey && !event.ctrlKey && /^[1-9]$/.test(event.key)) {
        const favorite = library.favorites[Number(event.key) - 1];
        if (!favorite) return;
        void app.openRepo(favorite);
      } else if (event.key === '?' && !event.ctrlKey && !event.altKey) {
        openShortcuts(app.t);
      } else return;
      event.preventDefault();
    };
    // The side buttons. Pressed over an open menu they only close it.
    const onMouse = (event: MouseEvent) => {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      if (event.type !== 'mousedown' || overlayOpen()) return;
      if (event.button === 3) app.history.back(); else app.history.forward();
    };
    window.addEventListener('mousedown', onMouse, true);
    window.addEventListener('mouseup', onMouse, true);
    window.addEventListener('focus', onFocus);
    window.addEventListener('blur', onBlur);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('mousedown', onMouse, true);
      window.removeEventListener('mouseup', onMouse, true);
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('keydown', onKey);
    };
  }, [app]);

  return <>
    <TopBar/>
    <div id="app-main">
      <Guard shows={settingsTab ?? (focusMode ? 'focus' : active)} t={t}>{settingsTab !== null ? <SettingsView tab={settingsTab}/>
        : !ready ? null
        : focusMode ? <div id="focus-wrap"><FocusFeed shell={shell} active repoPaths={tabs.map(tab => tab.path)} revision={revision} poll={poll} onJump={item => void app.jumpToPull(item)}/></div>
        : active ? <RepoView path={active}/> : <Welcome/>}</Guard>
    </div>
    <StatusBar/>
    {repoDialog && <RepoDialog tab={repoDialog}/>}
    <GitPrompts bridge={bridge} t={t}/>
    <NativeOffer/>
  </>;
}
