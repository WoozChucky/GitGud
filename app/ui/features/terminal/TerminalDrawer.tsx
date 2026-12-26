import { useEffect, useRef, useState, type PointerEvent } from 'react';
import { uiState } from '../../app/ui-state';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import type { TerminalSessions } from './sessions';
import './terminal.css';

const HEIGHT_KEY = 'gg.terminal.height', MIN = 120;
const limit = (height: number) => Math.max(MIN, Math.min(window.innerHeight - 260, height));

export function TerminalDrawer({ sessions, path, name, t, onHide }: { sessions: TerminalSessions; path: string; name: string; t: Translate; onHide: () => void }) {
  const host = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(() => limit(Number(uiState.get(HEIGHT_KEY)) || 260));

  useEffect(() => {
    sessions.attach(path, host.current!);
    const observer = new ResizeObserver(() => sessions.fit(path));
    observer.observe(host.current!);
    return () => observer.disconnect();
  }, [sessions, path]);

  function resize(event: PointerEvent<HTMLDivElement>) {
    event.preventDefault();
    const handle = event.currentTarget, startY = event.clientY, start = height;
    let latest = height;
    handle.setPointerCapture(event.pointerId);
    const move = (next: globalThis.PointerEvent) => setHeight(latest = limit(start + startY - next.clientY));
    const end = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
      uiState.set(HEIGHT_KEY, latest);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
  }

  return <section id="terminal-panel" style={{ height }} aria-label={t('terminal.label')}>
    <div id="terminal-resize" onPointerDown={resize}/>
    <header id="terminal-head">
      <Icon name="terminal"/><span>{t('terminal.label')}</span><span className="hint">{name}</span>
      <span className="spacer"/>
      <button className="icon-btn" title={t('terminal.hideTitle')} aria-label={t('terminal.hideTitle')} onClick={onHide}><Icon name="down"/></button>
      <button className="icon-btn" title={t('terminal.closeTitle')} aria-label={t('terminal.closeTitle')} onClick={() => { sessions.end(path); onHide(); }}><Icon name="cross"/></button>
    </header>
    <div id="terminal-host" ref={host}/>
  </section>;
}
