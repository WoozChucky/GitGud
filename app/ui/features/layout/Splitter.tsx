import { useState, type KeyboardEvent, type PointerEvent } from 'react';

/** A pane width that is remembered between sessions. */
export function usePaneWidth(key: string, initial: number, min: number, max: number) {
  const fit = (width: number) => Math.round(Math.max(min, Math.min(max, width)));
  const [width, setWidth] = useState(() => fit(Number(localStorage.getItem(key)) || initial));
  const change = (next: number) => {
    setWidth(fit(next));
    localStorage.setItem(key, String(fit(next)));
  };
  return { width, min, max, change, reset: () => change(initial) };
}

export function Splitter({ pane, side, label }: { pane: ReturnType<typeof usePaneWidth>; side: 'left' | 'right'; label: string }) {
  const [active, setActive] = useState(false);
  const direction = side === 'left' ? 1 : -1;
  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget, startX = event.clientX;
    const beside = side === 'left' ? handle.previousElementSibling : handle.nextElementSibling;
    const start = beside?.clientWidth || pane.width; // narrower than remembered in a small window
    handle.setPointerCapture(event.pointerId);
    setActive(true);
    const move = (next: globalThis.PointerEvent) => pane.change(start + direction * (next.clientX - startX));
    const end = () => {
      setActive(false);
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    pane.change(pane.width + direction * (event.key === 'ArrowRight' ? 1 : -1) * (event.shiftKey ? 32 : 8));
  }
  return <div className={'splitter' + (active ? ' active' : '')} role="separator" tabIndex={0} aria-orientation="vertical" aria-label={label} title={label}
    aria-valuemin={pane.min} aria-valuemax={pane.max} aria-valuenow={pane.width} onPointerDown={onPointerDown} onDoubleClick={pane.reset} onKeyDown={onKeyDown}/>;
}
