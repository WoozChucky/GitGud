import type { KeyboardEvent } from 'react';

/** Up and down go through the file rows in `list`, and the preview follows.
 * A held key only moves; the file it stops at opens when it is let go. */
export function walkFiles(event: KeyboardEvent<HTMLElement>, list: Element): boolean {
  if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return false;
  const open = (row: HTMLElement) => { if (!row.classList.contains('selected')) row.click(); };
  if (event.type === 'keyup') {
    open(event.currentTarget);
    return true;
  }
  const rows = [...list.querySelectorAll<HTMLElement>('.change-row')];
  const next = rows[rows.indexOf(event.currentTarget) + (event.key === 'ArrowDown' ? 1 : -1)];
  next?.focus();
  if (next && !event.repeat) open(next);
  return true;
}
