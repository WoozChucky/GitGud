import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';
import type { App } from '../../app/app';
import { gapAt, landing, pull } from '../../app/workspace';

/** So many pixels make a press a drag, as in the graph. */
const START = 5;
/** Pixels a second at the very edge of the strip. */
const SPEED = 900;
const LINE = 2;
/** The ghost keeps clear of the mouse, so that the line can be seen. */
const GHOST_X = 12, GHOST_Y = 16;

/** `line` is where in the window it lands, on the border between two tabs; null
 * when nothing would change. */
export type TabDrag = { path: string; line: number | null };

/** Takes a tab of the top bar to another place. With the pointer, because
 * Tauri keeps what HTML calls dragging for files from other programs: on
 * Windows the page is told that it begins and then nothing more. */
export function useTabDrag(app: App, strip: RefObject<HTMLDivElement | null>) {
  const { workspace } = app;
  const [drag, setDrag] = useState<TabDrag | null>(null);
  const ghost = useRef<HTMLElement | null>(null);
  const mouse = useRef({ x: 0, y: 0 });
  const cancel = useRef(() => {});
  useEffect(() => () => cancel.current(), []);

  const placeGhost = useCallback((node: HTMLElement | null) => {
    ghost.current = node;
    if (node) node.style.transform = `translate(${mouse.current.x + GHOST_X}px, ${mouse.current.y + GHOST_Y}px)`;
  }, []);

  function startDrag(event: ReactPointerEvent, path: string) {
    if (event.button !== 0 || event.pointerType === 'touch' || (event.target as Element).closest('button')) return;
    cancel.current();
    const host = strip.current!, { pointerId, clientX, clientY } = event;
    const open = workspace.store.get().tabs, { profile } = app.store.get();
    let live = false, over = false, frame = 0, before = 0, rest = 0;

    const isOver = () => {
      const { top, bottom } = host.getBoundingClientRect(), { x, y } = mouse.current;
      return y >= top && y < bottom && x >= 0 && x < window.innerWidth;
    };
    /** Where it lands if it is let go now. */
    const aim = () => {
      const { tabs } = workspace.store.get(), nodes = [...host.querySelectorAll<HTMLElement>('.repo-tab')];
      // Not drawn yet after a change.
      if (!isOver() || nodes.length !== tabs.length || nodes.some((node, at) => node.dataset.path !== tabs[at].path)) return null;
      const span = (node: Element) => { const { left, right } = node.getBoundingClientRect(); return [left, right]; };
      const seen = span(host), spans = nodes.map(span);
      const gap = gapAt(mouse.current.x, seen, spans), lands = landing(tabs, path, gap);
      if (!lands) return null;
      // A border that is out of sight is shown by the edge that it is behind.
      const border = lands.line < spans.length ? spans[lands.line][0] : spans[spans.length - 1][1];
      return { gap, line: Math.max(seen[0], Math.min(seen[1] - LINE, border - LINE / 2)) };
    };
    const show = () => {
      if (!live || over) return;
      placeGhost(ghost.current);
      const line = aim()?.line ?? null;
      setDrag(shown => shown?.path === path && shown.line === line ? shown : { path, line });
      if (!frame && strength()) { before = 0; frame = requestAnimationFrame(scroll); }
    };
    const strength = () => {
      const { left, right } = host.getBoundingClientRect();
      return isOver() ? pull(mouse.current.x, [left, right]) : 0;
    };
    const scroll = (now: number) => {
      frame = 0;
      // Whole pixels only: the browser forgets parts of one.
      rest += strength() * SPEED * (before ? Math.min(now - before, 50) : 16) / 1000;
      const whole = Math.trunc(rest);
      rest -= whole;
      host.scrollLeft += whole;
      show();
      before = now;
    };

    const move = (next: PointerEvent) => {
      if (next.pointerId !== pointerId) return;
      // It was let go where the page could not hear of it.
      if (!(next.buttons & 1)) return stop();
      mouse.current = { x: next.clientX, y: next.clientY };
      if (!live) {
        if (Math.abs(next.clientX - clientX) + Math.abs(next.clientY - clientY) < START) return;
        live = true;
        // From now on this is no click on whatever the mouse is let go on.
        window.addEventListener('click', swallow, true);
        for (const name of ['pointerup', 'pointerdown'] as const) window.addEventListener(name, letGo, true);
        host.setPointerCapture(pointerId);
      }
      show();
    };
    const drop = (end: PointerEvent) => {
      if (end.pointerId !== pointerId) return;
      mouse.current = { x: end.clientX, y: end.clientY };
      const lands = live ? aim() : null;
      stop();
      if (lands) workspace.moveTab(path, lands.gap);
    };
    const swallow = (event: Event) => { event.preventDefault(); event.stopPropagation(); };
    const letGo = () => {
      for (const name of ['pointerup', 'pointerdown'] as const) window.removeEventListener(name, letGo, true);
      // The click comes right after it.
      setTimeout(() => window.removeEventListener('click', swallow, true));
    };
    const onKey = (key: KeyboardEvent) => {
      if (!live || key.key !== 'Escape') return;
      swallow(key);
      stop();
    };
    const onMenu = (event: Event) => { if (live) swallow(event); };
    const check = () => {
      const { repos } = workspace.store.get(), now = app.store.get();
      if (now.switching || now.profile !== profile || open.some(tab => !repos[tab.path])) return stop();
      // Tabs can move or get wider meanwhile. Once that is drawn:
      if (live) requestAnimationFrame(show);
    };

    const forget = [workspace.store.subscribe(check), app.store.subscribe(check)];
    const stop = () => {
      over = true;
      cancel.current = () => {};
      cancelAnimationFrame(frame);
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', drop);
      window.removeEventListener('pointercancel', stop);
      window.removeEventListener('blur', stop);
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('contextmenu', onMenu, true);
      host.removeEventListener('lostpointercapture', stop);
      host.removeEventListener('scroll', show);
      for (const end of forget) end();
      if (!live) return;
      if (host.hasPointerCapture(pointerId)) host.releasePointerCapture(pointerId);
      setDrag(null);
    };
    cancel.current = stop;
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', drop);
    window.addEventListener('pointercancel', stop);
    window.addEventListener('blur', stop);
    window.addEventListener('keydown', onKey, true);
    window.addEventListener('contextmenu', onMenu, true);
    host.addEventListener('lostpointercapture', stop);
    host.addEventListener('scroll', show);
  }

  return { drag, placeGhost, startDrag };
}
