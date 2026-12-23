import { useEffect, useLayoutEffect, useRef, useState, type HTMLAttributes, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { Label, UserRef } from './hosting';
import type { Shell } from './shell';
import './hover-card.css';

const SHOW_DELAY = 300;
const MARGIN = 8;

/** A list row that shows a detail card, if it has one, beside it after a short hover. */
export function HoverRow({ card, children, onClick, ...rest }: HTMLAttributes<HTMLDivElement> & { card: (() => ReactNode) | null }) {
  const row = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const [shown, setShown] = useState(false);
  const hide = () => { clearTimeout(timer.current); setShown(false); };
  useEffect(() => () => clearTimeout(timer.current), []);
  return <div {...rest} ref={row}
    onMouseEnter={() => { timer.current = setTimeout(() => setShown(true), SHOW_DELAY); }}
    onMouseLeave={hide} onClick={event => { hide(); onClick?.(event); }}>
    {children}
    {shown && card && createPortal(<Card anchor={row.current!} onDismiss={hide}>{card()}</Card>, document.body)}
  </div>;
}

function Card({ anchor, onDismiss, children }: { anchor: HTMLElement; onDismiss: () => void; children: ReactNode }) {
  const card = useRef<HTMLDivElement>(null);
  // Beside the row, flipped left / shifted up to stay in the viewport.
  useLayoutEffect(() => {
    const el = card.current!;
    const row = anchor.getBoundingClientRect(), size = el.getBoundingClientRect();
    const right = row.right + MARGIN;
    el.style.left = Math.round(right + size.width > window.innerWidth - MARGIN ? Math.max(MARGIN, row.left - MARGIN - size.width) : right) + 'px';
    el.style.top = Math.round(Math.max(MARGIN, Math.min(row.top, window.innerHeight - MARGIN - size.height))) + 'px';
  }, [anchor]);
  useEffect(() => {
    document.addEventListener('scroll', onDismiss, true);
    return () => document.removeEventListener('scroll', onDismiss, true);
  }, []);
  return <div className="gg-tooltip" ref={card}>{children}</div>;
}

export function CardHead({ title, number }: { title: string; number?: string }) {
  return <div className="gg-tip-head"><span className="gg-tip-title">{title}</span>{number && <span className="gg-tip-num">{number}</span>}</div>;
}

export function CardUser({ user, shell }: { user: UserRef | null; shell: Shell }) {
  return <div className="gg-tip-line gg-tip-author"><Avatar user={user}/>
    <span className="gg-tip-author-name">{user?.login || shell.t('tooltip.unassigned')}</span></div>;
}

export function CardValue({ label, children }: { label: string; children: ReactNode }) {
  return <div className="gg-tip-line"><span className="gg-tip-label">{label}</span><span className="gg-tip-value">{children}</span></div>;
}

export function CardTime({ label, iso, shell }: { label: string; iso: string; shell: Shell }) {
  return <CardValue label={label}><CardTimeValue iso={iso} shell={shell}/></CardValue>;
}

/** Older dates are not relative, and one date is enough. */
export function CardTimeValue({ iso, shell }: { iso: string; shell: Shell }) {
  const date = new Date(iso), day = date.toLocaleDateString();
  const relative = shell.formatTime(iso);
  return Number.isNaN(date.getTime()) || relative === day ? relative : `${day} (${relative})`;
}

export function CardLabels({ labels, shell }: { labels: Label[]; shell: Shell }) {
  if (!labels.length) return null;
  return <div className="gg-tip-line gg-tip-labels"><span className="gg-tip-label">{shell.t('tooltip.labels')}</span>
    <span className="gg-tip-chips">{labels.map(label => <LabelChip label={label} key={label.name}/>)}</span></div>;
}

/** Filled with the provider colour, which arrives with or without its `#`. */
export function LabelChip({ label }: { label: Label }) {
  const hex = '#' + (label.color ?? '').replace(/^#/, '');
  const style = /^#[0-9a-f]{6}$/i.test(hex) ? { color: isLight(hex) ? '#000' : '#fff', borderColor: hex, background: hex } : undefined;
  return <span className="gg-chip" style={style}>{label.name}</span>;
}

/** Whether black text reads better than white on this colour (WCAG contrast). */
function isLight(hex: string): boolean {
  const [r, g, b] = [1, 3, 5].map(at => {
    const channel = parseInt(hex.slice(at, at + 2), 16) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.179;
}

/** Initials stand in for missing avatars and for provider URLs that 404. */
export function Avatar({ user }: { user: UserRef | null }) {
  const [failed, setFailed] = useState(false);
  return <span className="gg-avatar">{user?.avatar_url && !failed
    ? <img src={user.avatar_url} alt="" onError={() => setFailed(true)}/>
    : <span className="gg-avatar-initials">{(user?.login || '?').slice(0, 1).toUpperCase()}</span>}</span>;
}
