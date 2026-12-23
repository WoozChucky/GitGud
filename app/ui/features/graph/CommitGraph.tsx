import {
  useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore,
  type CSSProperties, type KeyboardEvent, type PointerEvent as ReactPointerEvent,
} from 'react';
import type { GraphFeed, GraphRef, GraphRow } from '../../app/types';
import { EmptyState } from '../../shared/EmptyState';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import type { Avatars } from './avatars';
import { BAND_MIN, bucketEdges, countLanes, fitColumns, fitLanes, graphWidth, laneX, loadColumns, MESSAGE_MIN, REF_MIN, ROW_H, saveColumns, type Columns } from './layout';
import { paintGraph, readLaneColors } from './paint';
import './graph.css';

const OVERSCAN = 20;
export type BranchEnd = { oid: string; name: string | null; kind: string };

export type CommitGraphProps = {
  feed: GraphFeed;
  /** Files changed in the working tree; 0 hides the row for them. */
  changes: number;
  /** null while the working changes are selected. */
  selected: string | null;
  avatars: Avatars | null;
  loadingMore: boolean;
  reveal: { oid: string } | null;
  t: Translate;
  formatTime: (seconds: number) => string;
  onLoadMore: () => void;
  onSelect: (row: GraphRow) => void;
  onSelectChanges: () => void;
  onCommitMenu: (row: GraphRow, x: number, y: number) => void;
  onRefMenu: (ref: GraphRef, row: GraphRow, x: number, y: number) => void;
  onRefCheckout: (ref: GraphRef) => void;
  onDrop: (source: BranchEnd, target: BranchEnd, x: number, y: number) => void;
};

type Drag = { source: BranchEnd; x: number; y: number; over: string | null };
const none = () => () => {};
const draggable = (ref: GraphRef) => ref.kind === 'branch' || ref.kind === 'remote';

/** The checked-out branch first, then local, remote, tags. */
function sortRefs(row: GraphRow, head: string | null): GraphRef[] {
  const rank = (ref: GraphRef) => ref.kind === 'branch' ? (row.is_head && ref.name === head ? 0 : 1) : ref.kind === 'remote' ? 2 : 3;
  return [...row.refs].sort((a, b) => rank(a) - rank(b));
}

export function CommitGraph(props: CommitGraphProps) {
  const { feed, changes, selected, avatars, t } = props;
  const scroller = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [view, setView] = useState({ top: 0, height: 0, width: 0 });
  const [preferred, setPreferred] = useState(loadColumns);
  const [pan, setPan] = useState(0);
  const [drag, setDrag] = useState<Drag | null>(null);
  const colors = useMemo(readLaneColors, []);
  const avatarVersion = useSyncExternalStore(avatars?.subscribe ?? none, avatars?.getVersion ?? (() => 0));
  const { buckets, lanes } = useMemo(() => ({ buckets: bucketEdges(feed), lanes: countLanes(feed) }), [feed]);

  const offset = changes > 0 ? 1 : 0;
  const total = feed.rows.length + offset;
  const columns = fitColumns(view.width, graphWidth(lanes, fitLanes(lanes, Infinity).pitch), preferred);
  const scale = useMemo(() => fitLanes(lanes, columns.band), [lanes, columns.band]);
  const maxPan = Math.max(0, graphWidth(lanes, scale.pitch) - columns.band);
  const shift = Math.min(pan, maxPan);

  const measure = useCallback(() => {
    const host = scroller.current;
    if (!host) return;
    setView(current => {
      const next = { top: host.scrollTop, height: host.clientHeight, width: host.clientWidth };
      return current.top === next.top && current.height === next.height && current.width === next.width ? current : next;
    });
  }, []);
  useLayoutEffect(() => {
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(scroller.current!);
    return () => observer.disconnect();
  }, [measure]);
  // Fewer rows can clamp the scroll position without a scroll event.
  useLayoutEffect(measure, [total, measure]);

  useLayoutEffect(() => {
    paintGraph({ canvas: canvas.current!, width: columns.band, height: view.height, top: view.top, pan: shift, scale, feed, buckets, offset, colors, avatars });
  }, [columns.band, view, shift, scale, feed, buckets, offset, colors, avatars, avatarVersion]);

  const nearEnd = view.height > 0 && view.top + view.height >= total * ROW_H - 4 * ROW_H;
  useEffect(() => { if (nearEnd) props.onLoadMore(); }, [nearEnd, total]);

  // Shift+wheel or a sideways swipe pans lanes that do not fit. React attaches
  // wheel listeners as passive, which could not stop the page from scrolling.
  useEffect(() => {
    const host = scroller.current!;
    const onWheel = (event: WheelEvent) => {
      const delta = event.shiftKey && !event.deltaX ? event.deltaY : event.deltaX;
      if (!delta || !maxPan) return;
      event.preventDefault();
      setPan(current => Math.max(0, Math.min(maxPan, Math.min(current, maxPan) + delta)));
    };
    host.addEventListener('wheel', onWheel, { passive: false });
    return () => host.removeEventListener('wheel', onWheel);
  }, [maxPan]);

  const scrollToRow = useCallback((index: number, centre: boolean) => {
    const host = scroller.current!;
    const top = index * ROW_H;
    if (centre) host.scrollTop = Math.max(0, top - host.clientHeight / 2);
    else if (top < host.scrollTop) host.scrollTop = top;
    else if (top + ROW_H > host.scrollTop + host.clientHeight) host.scrollTop = top + ROW_H - host.clientHeight;
    measure();
  }, [measure]);

  useEffect(() => {
    if (!props.reveal) return;
    const index = feed.rows.findIndex(row => row.oid === props.reveal!.oid);
    if (index < 0) return;
    const top = (index + offset) * ROW_H, host = scroller.current!;
    if (top < host.scrollTop || top + ROW_H > host.scrollTop + host.clientHeight) scrollToRow(index + offset, true);
    const x = laneX(feed.rows[index].lane, scale.pitch);
    if (x < shift || x > shift + columns.band) setPan(Math.max(0, x - columns.band / 2));
  }, [props.reveal]);

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget || event.ctrlKey || event.altKey || event.metaKey || !total) return;
    const current = selected === null ? 0 : feed.rows.findIndex(row => row.oid === selected) + offset;
    const page = Math.max(1, Math.floor(view.height / ROW_H) - 1);
    const target = { ArrowUp: current - 1, ArrowDown: current + 1, PageUp: current - page, PageDown: current + page, Home: 0, End: total - 1 }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const index = Math.max(0, Math.min(total - 1, target));
    if (offset && index === 0) props.onSelectChanges();
    else props.onSelect(feed.rows[index - offset]);
    scrollToRow(index, false);
  }

  function startDrag(event: ReactPointerEvent, ref: GraphRef, row: GraphRow) {
    if (event.button !== 0 || !draggable(ref)) return;
    const { clientX, clientY } = event;
    const source: BranchEnd = { oid: row.oid, name: ref.name, kind: ref.kind };
    let live = false;
    const under = (x: number, y: number) => {
      const nodes = document.elementsFromPoint(x, y);
      return {
        row: nodes.find((node): node is HTMLElement => node instanceof HTMLElement && !!node.dataset.oid && scroller.current!.contains(node)),
        chip: nodes.find((node): node is HTMLElement => node instanceof HTMLElement && !!node.dataset.ref),
      };
    };
    const move = (next: PointerEvent) => {
      if (!live && Math.abs(next.clientX - clientX) + Math.abs(next.clientY - clientY) < 5) return;
      live = true;
      setDrag({ source, x: next.clientX, y: next.clientY, over: under(next.clientX, next.clientY).row?.dataset.oid ?? null });
    };
    const finish = (end: PointerEvent | null) => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', finish);
      window.removeEventListener('pointercancel', cancel);
      window.removeEventListener('keydown', onKey, true);
      setDrag(null);
      if (!live || !end) return;
      const { row: target, chip } = under(end.clientX, end.clientY);
      const targetRow = target && feed.rows.find(other => other.oid === target.dataset.oid);
      if (!targetRow) return;
      // The chip under the pointer, else the row's first local branch.
      const targetRef = chip && target.contains(chip) ? { name: chip.dataset.ref!, kind: chip.dataset.kind! }
        : targetRow.refs.find(other => other.kind === 'branch') ?? null;
      props.onDrop(source, { oid: targetRow.oid, name: targetRef?.name ?? null, kind: targetRef?.kind ?? 'commit' }, end.clientX, end.clientY);
    };
    const cancel = () => finish(null);
    const onKey = (key: globalThis.KeyboardEvent) => {
      if (key.key !== 'Escape') return;
      key.preventDefault();
      key.stopPropagation();
      cancel();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', finish);
    window.addEventListener('pointercancel', cancel);
    window.addEventListener('keydown', onKey, true);
  }

  const first = Math.max(0, Math.floor(view.top / ROW_H) - OVERSCAN);
  const last = Math.min(total, Math.ceil((view.top + view.height) / ROW_H) + OVERSCAN);
  const rows = [];
  for (let index = first; index < last; index++) {
    const style: CSSProperties = { top: index * ROW_H };
    if (offset && index === 0) {
      rows.push(<div key="changes" className={'graph-row wip' + (selected === null ? ' selected' : '')} style={style}
        role="option" aria-selected={selected === null} onClick={props.onSelectChanges}>
        <span/><span/><span className="gr-msg"><span className="graph-subject">{t('tabs.commits.wip', { n: changes })}</span></span>
      </div>);
      continue;
    }
    const row = feed.rows[index - offset];
    const refs = sortRefs(row, feed.head_branch);
    rows.push(<div key={row.oid} data-oid={row.oid} role="option" aria-selected={row.oid === selected}
      className={'graph-row' + (row.is_head ? ' head' : '') + (row.oid === selected ? ' selected' : '') + (row.oid === drag?.over ? ' drop-target' : '')}
      style={{ ...style, '--row-lane': colors[row.lane % colors.length] } as CSSProperties}
      onClick={() => props.onSelect(row)}
      onContextMenu={event => { event.preventDefault(); props.onSelect(row); props.onCommitMenu(row, event.clientX, event.clientY); }}>
      <span className="gr-refs">
        {row.is_head && !feed.head_branch && <span className="ref-badge head">HEAD</span>}
        {refs.map((ref, position) => {
          const current = row.is_head && ref.kind === 'branch' && ref.name === feed.head_branch;
          return <span key={ref.kind + ref.name} data-ref={draggable(ref) ? ref.name : undefined} data-kind={ref.kind} title={ref.name}
            className={`ref-badge ${ref.kind}` + (current ? ' head' : '') + (position > 0 ? ' extra' : '') + (drag?.source.name === ref.name && drag.source.oid === row.oid ? ' dragging' : '')}
            onPointerDown={event => startDrag(event, ref, row)}
            onDoubleClick={event => { event.stopPropagation(); if (!current) props.onRefCheckout(ref); }}
            onContextMenu={event => { event.preventDefault(); event.stopPropagation(); props.onRefMenu(ref, row, event.clientX, event.clientY); }}>
            {current && <Icon name="check"/>}<span className="ref-name">{ref.name}</span>
          </span>;
        })}
        {refs.length > 1 && <span className="ref-more">+{refs.length - 1}</span>}
      </span>
      <span/>
      <span className="gr-msg">
        <span className="graph-subject" title={row.subject}>{row.subject}</span>
        <span className="graph-meta">{row.author_name} · {props.formatTime(row.author_time)}</span>
      </span>
    </div>);
  }

  const vars = { '--ref-w': columns.ref + 'px', '--band-w': columns.band + 'px' } as CSSProperties;
  const resizer = (column: keyof Columns, label: string) => <ColumnResizer label={label} column={column} columns={columns} available={view.width}
    onChange={setPreferred} onCommit={saveColumns}/>;
  return <div id="graph-pane" className={view.width && view.width - columns.ref - columns.band < 260 ? 'narrow' : ''} style={vars}>
    <div id="graph-header">
      <span>{t('tabs.commits.colBranchTag')}</span><span>{t('tabs.commits.colGraph')}</span><span>{t('tabs.commits.colMessage')}</span>
      {resizer('ref', t('tabs.commits.resizeBranchTitle'))}
      {resizer('band', t('tabs.commits.resizeGraphTitle'))}
    </div>
    <GraphFind feed={feed} selected={selected} t={t} onSelect={props.onSelect} onReveal={index => scrollToRow(index + offset, true)}/>
    <div id="graph-container" ref={scroller} tabIndex={0} role="listbox" aria-label={t('tabLabels.commits')} onScroll={measure} onKeyDown={onKeyDown}>
      <div id="graph-band" style={{ height: view.height, width: columns.band, marginLeft: columns.ref }}>
        <canvas ref={canvas} style={{ width: columns.band, height: view.height }}/>
      </div>
      <div id="graph-rows" style={{ height: total * ROW_H, marginTop: -view.height }}>{rows}</div>
      {props.loadingMore && <div className="graph-loading">{t('tabs.commits.loadingMore')}</div>}
    </div>
    {total === 0 && <div id="graph-empty"><EmptyState icon="commit" title={t('empty.graphTitle')} hint={t('empty.graphHint')}/></div>}
    {drag && <div className={`gg-drag-ghost ref-badge ${drag.source.kind}`} style={{ left: drag.x + 10, top: drag.y + 8 }}>{drag.source.name}</div>}
  </div>;
}

/** Drag, arrow keys, or double-click for the automatic width. */
function ColumnResizer({ label, column, columns, available, onChange, onCommit }: {
  label: string; column: keyof Columns; columns: Columns; available: number; onChange: (columns: Columns | null) => void; onCommit: (columns: Columns | null) => void;
}) {
  const [active, setActive] = useState(false);
  const min = column === 'ref' ? REF_MIN : BAND_MIN;
  const max = Math.max(min, available - (column === 'ref' ? columns.band : columns.ref) - MESSAGE_MIN);
  const resized = (start: Columns, delta: number) => ({ ...start, [column]: Math.round(Math.max(min, Math.min(max, start[column] + delta))) });
  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget, startX = event.clientX, start = columns;
    let latest: Columns | null = null;
    handle.setPointerCapture(event.pointerId);
    setActive(true);
    const move = (next: PointerEvent) => onChange(latest = resized(start, next.clientX - startX));
    const end = () => {
      setActive(false);
      for (const name of ['pointerup', 'pointercancel'] as const) handle.removeEventListener(name, end);
      handle.removeEventListener('pointermove', move);
      if (latest) onCommit(latest);
    };
    handle.addEventListener('pointermove', move);
    for (const name of ['pointerup', 'pointercancel'] as const) handle.addEventListener(name, end);
  }
  const apply = (next: Columns | null) => { onChange(next); onCommit(next); };
  return <div className={'graph-col-resizer' + (active ? ' active' : '')} data-column={column} role="separator" tabIndex={0} aria-orientation="vertical"
    aria-label={label} title={label} aria-valuemin={min} aria-valuemax={max} aria-valuenow={columns[column]}
    onPointerDown={onPointerDown} onDoubleClick={() => apply(null)}
    onKeyDown={event => {
      if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
      event.preventDefault();
      apply(resized(columns, (event.shiftKey ? 32 : 8) * (event.key === 'ArrowLeft' ? -1 : 1)));
    }}/>;
}

/** Ctrl+F: search in the loaded commits. */
function GraphFind({ feed, selected, t, onSelect, onReveal }: { feed: GraphFeed; selected: string | null; t: Translate; onSelect: (row: GraphRow) => void; onReveal: (index: number) => void }) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.key.toLowerCase() !== 'f' || document.querySelector('[role="dialog"]')) return;
      event.preventDefault();
      setOpen(true);
      input.current?.select();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  const matches = useMemo(() => {
    const text = query.trim().toLowerCase();
    if (!text) return [];
    return feed.rows.flatMap((row, index) =>
      row.oid.startsWith(text) || [row.subject, row.author_name, ...row.refs.map(ref => ref.name)].some(value => value.toLowerCase().includes(text)) ? [index] : []);
  }, [feed, query]);
  const at = feed.rows.findIndex(row => row.oid === selected);
  const position = matches.indexOf(at);

  /** To the nearest match from the selected commit: 1 down, -1 up, 0 may stay. */
  function go(step: -1 | 0 | 1) {
    if (!matches.length) return;
    const next = step < 0 ? matches.filter(index => index < at).at(-1) ?? matches.at(-1)!
      : matches.find(index => step ? index > at : index >= at) ?? matches[0];
    if (next !== at) onSelect(feed.rows[next]);
    onReveal(next);
  }
  useEffect(() => {
    if (!query.trim()) return;
    const timer = setTimeout(() => go(0), 150); // once typing pauses
    return () => clearTimeout(timer);
  }, [query]);
  if (!open) return null;

  const close = () => { setOpen(false); setQuery(''); };
  return <div id="graph-find" role="search">
    <input type="text" ref={input} autoFocus spellCheck={false} placeholder={t('tabs.commits.findPlaceholder')} value={query}
      onChange={event => setQuery(event.target.value)}
      onKeyDown={event => {
        if (event.key === 'Escape') close();
        else if (event.key === 'Enter') go(event.shiftKey ? -1 : 1);
      }}/>
    <span className="hint">{query.trim() ? (matches.length ? `${position < 0 ? '–' : position + 1}/${matches.length}` : t('tabs.commits.findNone')) : ''}</span>
    <button className="icon-btn" title={t('tabs.commits.findPrevious')} aria-label={t('tabs.commits.findPrevious')} onClick={() => go(-1)}><Icon name="up"/></button>
    <button className="icon-btn" title={t('tabs.commits.findNext')} aria-label={t('tabs.commits.findNext')} onClick={() => go(1)}><Icon name="down"/></button>
    <button className="icon-btn" title={t('common.close')} aria-label={t('common.close')} onClick={close}><Icon name="cross"/></button>
  </div>;
}
