import { useState, type KeyboardEvent, type PointerEvent } from 'react';
import { uiState } from '../../app/ui-state';

/** A pane size that is remembered between sessions: a width in pixels, or for
 * panes above each other a share of the height in percent. */
export function usePaneSize(key: string, initial: number, min: number, max: number) {
  const fit = (size: number) => Math.round(Math.max(min, Math.min(max, size)) * 10) / 10;
  const [size, setSize] = useState(() => fit(Number(uiState.get(key)) || initial));
  const change = (next: number) => {
    setSize(fit(next));
    uiState.set(key, fit(next));
  };
  return { size, min, max, change, reset: () => change(initial) };
}

export function Splitter({ pane, side, label }: { pane: ReturnType<typeof usePaneSize>; side: 'left' | 'right' | 'top'; label: string }) {
  const [active, setActive] = useState(false);
  const direction = side === 'right' ? -1 : 1;
  const stacked = side === 'top';
  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget, from = stacked ? event.clientY : event.clientX;
    const beside = side === 'right' ? handle.nextElementSibling : handle.previousElementSibling;
    // What it measures now: a small window can make it smaller than remembered.
    const unit = stacked ? (handle.parentElement?.clientHeight ?? 0) / 100 || 1 : 1;
    const start = (stacked ? beside?.clientHeight : beside?.clientWidth) || pane.size * unit;
    handle.setPointerCapture(event.pointerId);
    setActive(true);
    const move = (next: globalThis.PointerEvent) => pane.change((start + direction * ((stacked ? next.clientY : next.clientX) - from)) / unit);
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
    const [less, more] = stacked ? ['ArrowUp', 'ArrowDown'] : ['ArrowLeft', 'ArrowRight'];
    if (event.key !== less && event.key !== more) return;
    event.preventDefault();
    pane.change(pane.size + direction * (event.key === more ? 1 : -1) * (stacked ? 2 : 8) * (event.shiftKey ? 4 : 1));
  }
  return <div className={'splitter' + (active ? ' active' : '')} role="separator" tabIndex={0} aria-orientation={stacked ? 'horizontal' : 'vertical'} aria-label={label} title={label}
    aria-valuemin={pane.min} aria-valuemax={pane.max} aria-valuenow={Math.round(pane.size)} onPointerDown={onPointerDown} onDoubleClick={pane.reset} onKeyDown={onKeyDown}/>;
}
