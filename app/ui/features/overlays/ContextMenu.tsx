import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import './context-menu.css';

export type MenuItem = {
  label: string;
  disabled?: boolean;
  danger?: boolean;
  /** Hairline above this item. */
  sep?: boolean;
  /** Non-interactive note row. */
  hint?: boolean;
  /** Leaves the item out, for actions that make no sense here. */
  hidden?: boolean;
  children?: MenuItem[];
  onPick?: () => void;
};
export type ContextMenuProps = {
  x: number;
  y: number;
  items: MenuItem[];
  /** Presses on the element that toggles the menu never count as "outside". */
  anchor?: HTMLElement;
  onClose: () => void;
};

const MARGIN = 8;
const shown = (items: MenuItem[]): MenuItem[] =>
  items.filter(item => !item.hidden).map(item => item.children ? { ...item, children: shown(item.children) } : item);
const enabledItems = (host: HTMLElement | null) =>
  host ? [...host.querySelectorAll<HTMLButtonElement>(':scope > .gg-menu-item:not(:disabled)')] : [];

function place(el: HTMLElement, x: number, y: number) {
  const height = el.getBoundingClientRect().height;
  el.style.left = Math.round(x) + 'px';
  el.style.top = Math.round(Math.max(MARGIN, Math.min(y, window.innerHeight - MARGIN - height))) + 'px';
}

export function ContextMenu({ x, y, items: given, anchor, onClose }: ContextMenuProps) {
  const items = useMemo(() => shown(given), [given]);
  const menu = useRef<HTMLDivElement>(null);
  const flyout = useRef<HTMLDivElement>(null);
  const parents = useRef(new Map<number, HTMLButtonElement>());
  const [active, setActive] = useState<number | null>(null);
  const [open, setOpen] = useState<number | null>(null);

  // At the cursor, flipped left / shifted up to stay in the viewport.
  useLayoutEffect(() => {
    const el = menu.current!;
    const width = el.getBoundingClientRect().width;
    place(el, x + width > window.innerWidth - MARGIN ? Math.max(MARGIN, x - width) : x, y);
  }, [x, y, items]);

  useEffect(() => { menu.current!.focus(); }, []);

  // Beside its parent item, flipped left at the viewport edge.
  useLayoutEffect(() => {
    if (open === null) return;
    const el = flyout.current!;
    const parent = parents.current.get(open)!.getBoundingClientRect();
    const width = el.getBoundingClientRect().width;
    const right = parent.right + 4;
    place(el, right + width > window.innerWidth - MARGIN ? Math.max(MARGIN, parent.left - width - 4) : right, parent.top);
    enabledItems(el)[0]?.focus();
  }, [open]);

  useEffect(() => {
    const outside = (event: Event) => {
      const target = event.target as Node | null;
      if (target && (anchor?.contains(target) || menu.current?.contains(target) || flyout.current?.contains(target))) return;
      onClose();
    };
    // A tick late, so the press that opened the menu cannot close it.
    const timer = setTimeout(() => {
      document.addEventListener('mousedown', outside, true);
      document.addEventListener('scroll', outside, true);
      window.addEventListener('resize', onClose);
    }, 0);
    return () => {
      clearTimeout(timer);
      document.removeEventListener('mousedown', outside, true);
      document.removeEventListener('scroll', outside, true);
      window.removeEventListener('resize', onClose);
    };
  }, [anchor, onClose]);

  function pick(item: MenuItem) {
    onClose();
    item.onPick?.();
  }

  function onMenuKey(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      onClose();
    } else if (event.key === 'ArrowRight' && active !== null && items[active].children) {
      event.preventDefault();
      setOpen(active);
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const usable = items.flatMap((item, index) => item.hint || item.disabled ? [] : [index]);
      if (!usable.length) return;
      const step = event.key === 'ArrowDown' ? 1 : -1;
      const from = active === null ? (step > 0 ? -1 : 0) : usable.indexOf(active);
      setActive(usable[(from + step + usable.length) % usable.length]);
    } else if (event.key === 'Enter' && active !== null && event.target === menu.current) {
      event.preventDefault();
      const item = items[active];
      if (item.children) setOpen(active);
      else pick(item);
    }
  }

  function onFlyoutKey(event: KeyboardEvent) {
    event.stopPropagation();
    if (event.key === 'Escape') {
      event.preventDefault();
      onClose();
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      setOpen(null);
      menu.current!.focus();
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const list = enabledItems(flyout.current);
      if (!list.length) return;
      const step = event.key === 'ArrowDown' ? 1 : -1;
      const from = list.indexOf(document.activeElement as HTMLButtonElement);
      list[(from + step + list.length) % list.length].focus();
    }
  }

  const itemClass = (item: MenuItem, index?: number) =>
    'gg-menu-item' + (item.danger ? ' danger' : '') + (index !== undefined && index === active ? ' active' : '');

  return <>
    <div className="gg-menu" role="menu" tabIndex={-1} ref={menu} onKeyDown={onMenuKey} onContextMenu={event => event.preventDefault()}>
      {items.map((item, index) => {
        if (item.hint) return <div className="gg-menu-hint" key={index}>{item.label}</div>;
        return [
          item.sep && index > 0 && <div className="gg-menu-sep" key={index + 'sep'}/>,
          <button type="button" role="menuitem" key={index} className={itemClass(item, index)} disabled={item.disabled}
            aria-haspopup={item.children ? 'menu' : undefined} aria-expanded={item.children ? open === index : undefined}
            ref={el => { if (el) parents.current.set(index, el); else parents.current.delete(index); }}
            onMouseEnter={() => { setActive(index); if (item.children) setOpen(index); }}
            onClick={() => item.children ? setOpen(index) : pick(item)}>
            {item.label}{item.children && <span className="gg-menu-arrow"/>}
          </button>,
        ];
      })}
    </div>
    {open !== null && <div className="gg-menu gg-menu-flyout" role="menu" ref={flyout} onKeyDown={onFlyoutKey}
      onContextMenu={event => event.preventDefault()}>
      {items[open].children!.map((item, index) => <button type="button" role="menuitem" key={index} className={itemClass(item)}
        disabled={item.disabled} onClick={() => pick(item)}>{item.label}</button>)}
    </div>}
  </>;
}
