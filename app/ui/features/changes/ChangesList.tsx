import { type CSSProperties, type KeyboardEvent } from 'react';
import { EmptyState } from '../../shared/EmptyState';
import { FileTree } from '../../shared/FileTree';
import { Icon } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import { Splitter, usePaneSize } from '../layout/Splitter';
import './changes.css';

export type ChangeSide = 'unstaged' | 'staged';
export type ChangeEntry = { path: string; kind: string; label: string; xy: string; origPath?: string };
export type ChangesListProps = {
  unstaged: ChangeEntry[];
  staged: ChangeEntry[];
  viewMode: 'path' | 'tree';
  collapsed: Set<string>;
  selected: { path: string; side: ChangeSide } | null;
  t: Translate;
  onSelect: (entry: ChangeEntry, side: ChangeSide) => void;
  onStage: (paths: string[]) => void;
  onUnstage: (paths: string[]) => void;
  onDiscard: (entries: ChangeEntry[]) => void;
  onContext: (entry: ChangeEntry, side: ChangeSide, x: number, y: number) => void;
  onToggleFolder: (path: string) => void;
};

function ChangeRow({ entry, side, depth, props }: { entry: ChangeEntry; side: ChangeSide; depth: number; props: ChangesListProps }) {
  const { t } = props;
  const selected = props.selected?.path === entry.path && props.selected.side === side;
  const staged = side === 'staged';
  const slash = entry.path.replace(/\/$/, '').lastIndexOf('/');
  const move = () => staged ? props.onUnstage([entry.path]) : props.onStage([entry.path]);
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget) return;
    if (event.key === 'Enter') props.onSelect(entry, side);
    else if (event.key === ' ') move();
    else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      const rows = [...event.currentTarget.closest('section')!.parentElement!.querySelectorAll<HTMLElement>('.change-row')];
      rows[rows.indexOf(event.currentTarget) + (event.key === 'ArrowDown' ? 1 : -1)]?.focus();
    } else return;
    event.preventDefault();
  }
  const action = (icon: 'plus' | 'minus' | 'trash', label: string, run: () => void) =>
    <button className="icon-btn" title={label} aria-label={label} onClick={event => { event.stopPropagation(); run(); }}><Icon name={icon}/></button>;
  return <div className={'change-row' + (selected ? ' selected' : '')} tabIndex={0} data-side={side} style={{ paddingLeft: 12 + depth * 14 }}
    title={entry.origPath ? `${entry.origPath} → ${entry.path}` : entry.path}
    onClick={() => props.onSelect(entry, side)} onKeyDown={onKeyDown}
    onContextMenu={event => { event.preventDefault(); props.onContext(entry, side, event.clientX, event.clientY); }}>
    <span className={'state state-' + entry.kind}>{entry.kind === 'conflicted' ? '!' : entry.kind === 'untracked' ? '+' : entry.xy[staged ? 0 : 1]}</span>
    <span className="change-path">{props.viewMode === 'path' && slash > 0 && <span className="change-folder">{entry.path.slice(0, slash + 1)}</span>}
      <span className="change-name">{entry.path.slice(slash + 1)}</span></span>
    <span className="row-actions">
      {!staged && entry.kind !== 'conflicted' && action('trash', t('menu.discardFile'), () => props.onDiscard([entry]))}
      {entry.kind !== 'conflicted' && action(staged ? 'minus' : 'plus', t(staged ? 'tabs.changes.unstage' : 'tabs.changes.stage'), move)}
    </span>
  </div>;
}

export function ChangesList(props: ChangesListProps) {
  const { t, unstaged, staged } = props;
  const upper = usePaneSize('gg.split.changes', 50, 10, 90);
  if (!unstaged.length && !staged.length) return <EmptyState icon="check" title={t('empty.changesTitle')} hint={t('empty.changesHint')} compact/>;
  const section = (entries: ChangeEntry[], side: ChangeSide, style?: CSSProperties) => {
    const row = (entry: ChangeEntry, depth: number) => <ChangeRow key={entry.path} entry={entry} side={side} depth={depth} props={props}/>;
    const movable = entries.filter(entry => entry.kind !== 'conflicted');
    return <section style={style} aria-label={t(side === 'staged' ? 'tabs.changes.stagedFiles' : 'tabs.changes.unstagedFiles', { n: entries.length })}>
      <div className="rp-section-head"><span>{t(side === 'staged' ? 'tabs.changes.stagedFiles' : 'tabs.changes.unstagedFiles', { n: entries.length })}</span>
        {side === 'unstaged' && movable.length > 0 && <>
          <button className="stage-all-btn btn-ghost" onClick={() => props.onDiscard(movable)}>{t('tabs.changes.discardAll')}</button>
          <button className="stage-all-btn" title={t('tabs.changes.stageAllTitle')} onClick={() => props.onStage(movable.map(entry => entry.path))}>{t('tabs.changes.stageAll')}</button>
        </>}
        {side === 'staged' && movable.length > 0 &&
          <button className="stage-all-btn" onClick={() => props.onUnstage(movable.map(entry => entry.path))}>{t('tabs.changes.unstageAll')}</button>}
      </div>
      {props.viewMode === 'tree'
        ? <FileTree items={entries} collapsed={props.collapsed} onToggleFolder={props.onToggleFolder} renderFile={row}/>
        : entries.map(entry => row(entry, 0))}
    </section>;
  };
  return <>
    {section(unstaged, 'unstaged', { flex: `0 1 ${upper.size}%` })}
    <Splitter pane={upper} side="top" label={t('tabs.changes.resizeLists')}/>
    {section(staged, 'staged')}
  </>;
}
