import type { KeyboardEvent, ReactNode } from 'react';
import { useApp } from '../../app/context';
import { Icon, type IconName } from '../../shared/Icon';
import { openMenu } from '../overlays/overlays';
import type { MenuItem } from '../overlays/ContextMenu';

export type Action = { icon: IconName; label: string; onClick: (event: { currentTarget: HTMLElement }) => void; disabled?: boolean };

export function IconButton({ icon, label, onClick, disabled }: Action) {
  return <button type="button" className="icon-btn" title={label} aria-label={label} disabled={disabled}
    onClick={event => { event.stopPropagation(); onClick(event); }}><Icon name={icon}/></button>;
}

export function openMenuBelow(anchor: HTMLElement, items: MenuItem[], onClose?: () => void): void {
  const box = anchor.getBoundingClientRect();
  openMenu(box.left, box.bottom + 4, items, { anchor, onClose });
}

export type SectionProps = {
  id: string;
  icon: IconName;
  title: string;
  /** null hides the number, e.g. before a network list has loaded. */
  count: number | null;
  open: boolean;
  onToggle: () => void;
  actions?: Action[];
  children: ReactNode;
};

export function Section({ id, icon, title, count, open, onToggle, actions = [], children }: SectionProps) {
  return <section className={'side-section' + (open ? ' open' : '')} id={'section-' + id}>
    <header className="side-head">
      <button type="button" className="side-toggle" aria-expanded={open} aria-controls={'body-' + id} onClick={onToggle}>
        <span className="side-chevron"><Icon name="right"/></span><Icon name={icon}/><span className="side-title">{title}</span>
        {count !== null && <span className="side-count">{count}</span>}
      </button>
      {actions.map(action => <IconButton key={action.label} {...action}/>)}
    </header>
    <div className="side-body" id={'body-' + id} hidden={!open}>{children}</div>
  </section>;
}

export type RowProps = {
  icon: IconName;
  label: string;
  title?: string;
  depth?: number;
  current?: boolean;
  dim?: boolean;
  badges?: ReactNode;
  actions?: Action[];
  menu?: () => MenuItem[];
  onSelect?: () => void;
  /** Double-click or Enter. */
  onActivate?: () => void;
  expanded?: boolean;
};

/** Arrow keys walk every visible row of the panel, across sections. */
function moveFocus(event: KeyboardEvent<HTMLElement>, step: number): void {
  const rows = [...event.currentTarget.closest('#sidebar')!.querySelectorAll<HTMLElement>('.side-row')].filter(row => !row.closest('[hidden]'));
  rows[rows.indexOf(event.currentTarget) + step]?.focus();
}

export function Row(props: RowProps) {
  const { t } = useApp();
  const { icon, label, menu, actions = [], onSelect, onActivate } = props;
  return <div className={'side-row' + (props.current ? ' current' : '') + (props.dim ? ' dim' : '')} role="treeitem" tabIndex={0} title={props.title ?? label}
    aria-current={props.current || undefined} aria-expanded={props.expanded} style={{ paddingLeft: 22 + (props.depth ?? 0) * 14 }}
    onClick={onSelect} onDoubleClick={onActivate}
    onKeyDown={event => {
      if (event.target !== event.currentTarget) return;
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') moveFocus(event, event.key === 'ArrowDown' ? 1 : -1);
      else if (event.key === 'Enter') (onActivate ?? onSelect)?.();
      else if (event.key === ' ') onSelect?.();
      else return;
      event.preventDefault();
    }}
    onContextMenu={menu && (event => {
      event.preventDefault();
      // The menu key reports no position: open next to the row instead.
      if (event.clientX || event.clientY) openMenu(event.clientX, event.clientY, menu());
      else openMenuBelow(event.currentTarget, menu());
    })}>
    <Icon name={icon}/><span className="side-label">{label}</span>{props.badges}
    {(menu || actions.length > 0) && <span className="side-actions" onDoubleClick={event => event.stopPropagation()}>
      {actions.map(action => <IconButton key={action.label} {...action}/>)}
      {menu && <IconButton icon="more" label={t('common.actions')} onClick={event => openMenuBelow(event.currentTarget, menu())}/>}
    </span>}
  </div>;
}
