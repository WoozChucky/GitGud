import { Fragment, useEffect, useRef, useState } from 'react';
import { DetailCard } from '../../shared/DetailCard';
import { EmptyState } from '../../shared/EmptyState';
import { HoverRow } from '../../shared/HoverCard';
import { STATE_KEYS, type Host, type PullJump, type PullRequest, type PullState } from '../../shared/hosting';
import { Icon } from '../../shared/Icon';
import { matchesQuery, repoKey, RepoItemsNotice, useRepoItems } from '../../shared/repoItems';
import type { Shell } from '../../shared/shell';
import { Toggle } from '../../shared/Toggle';
import { PullDetail } from './PullDetail';
import './rows.css';
import './pulls.css';

export type PullsPanelProps = {
  shell: Shell;
  repoPath: string | null;
  /** The section is expanded and visible; nothing is requested otherwise. */
  active: boolean;
  /** Bump to reload, e.g. after connecting an account. */
  revision: number;
  /** Bump to look for news without disturbing what is shown. */
  poll: number;
  /** Opens one PR's detail; a new object is a new request (Focus view jumps). */
  jump: PullJump | null;
  /** null = not loaded. */
  onCount: (count: number | null) => void;
};

export function PullsPanel({ shell, repoPath, active, revision, poll, jump, onCount }: PullsPanelProps) {
  const { t } = shell;
  const [state, setState] = useState<PullState>('open');
  const [search, setSearch] = useState('');
  const [reload, setReload] = useState(0);
  // Tied to where it was read from: PR numbers mean something else elsewhere.
  const [selected, setSelected] = useState<Selected | null>(null);
  useEffect(() => { if (jump) setSelected({ ...jump, isLed: true }); }, [jump]);

  return <div id="pulls-panel">
    <div id="pulls-head">
      <Toggle id="pulls-state-toggle" className="pulls-state" value={state} onChange={next => { setState(next); setSelected(null); }}
        options={(['open', 'merged', 'closed'] as const).map(value => ({ value, label: t(STATE_KEYS[value]) }))}/>
      <span className="spacer"/>
      <button className="icon-btn" id="btn-pulls-refresh" title={t('common.refreshTitle')} aria-label={t('common.refreshTitle')} onClick={() => setReload(current => current + 1)}><Icon name="fetch"/></button>
    </div>
    {repoPath !== null && <RepoPulls key={repoPath + '\0' + state} {...{ shell, repoPath, active, poll, state, search, onCount }}
      revision={revision + reload} onSearch={setSearch} onRetry={() => setReload(current => current + 1)}
      selected={selected?.repoPath === repoPath ? selected : null} onSelect={next => setSelected(next && { repoPath, ...next, isLed: false })}/>}
  </div>;
}

/** `isLed` when it was not opened in this list. */
type Selected = PullJump & { isLed: boolean };

/** Keyed by repo and filter, so a late response is dropped with its instance. */
function RepoPulls(props: {
  shell: Shell; repoPath: string; active: boolean; revision: number; poll: number; state: PullState;
  search: string; onSearch: (search: string) => void; onRetry: () => void;
  selected: Selected | null; onSelect: (next: { host: Host; pr: PullRequest } | null) => void; onCount: (count: number | null) => void;
}) {
  const { shell, state, selected, search } = props;
  const { t } = shell;
  const { view, host, loaded } = useRepoItems<PullRequest>({ ...props, command: 'repo_pulls', limit: 50 });
  // `origin` can be another repository by now: the same number is another pull request there.
  const isElsewhere = selected && host && repoKey(selected.host) !== repoKey(host);
  const asked = useRef<Selected | null>(null);
  useEffect(() => {
    if (!isElsewhere || view.kind === 'loading') return;
    if (selected.isLed && asked.current !== selected) {
      // Or it was another one when this list was read.
      asked.current = selected;
      return props.onRetry();
    }
    const { repo } = selected.host;
    if (selected.isLed) shell.toast(t('tabs.pulls.elsewhere', { number: selected.pr.number, repo: `${repo.owner}/${repo.name}` }));
    props.onSelect(null);
  }, [isElsewhere, selected, view.kind]);
  const shown = isElsewhere ? null : selected;
  const items = view.kind === 'items' ? view.items : [];
  const matches = (pr: PullRequest) => matchesQuery(search, '#' + pr.number, pr.title, pr.author.login);
  // Prefer the refreshed copy; its state or title may have changed.
  const detail = shown && (items.find(pr => pr.number === shown.pr.number) ?? shown.pr);
  // The open one stays, with what is being written in it, wherever it came from.
  const rows = items.filter(pr => matches(pr) || pr === detail);
  if (detail && !rows.includes(detail)) rows.unshift(detail);

  return <>
    {items.length > 0 && <input id="pulls-search" type="text" autoComplete="off" spellCheck={false} placeholder={t('tabs.pulls.searchPh')}
      value={search} onChange={event => props.onSearch(event.target.value)}/>}
    <RepoItemsNotice id="pulls" icon="pulls" view={view} empty={t('tabs.pulls.noPrs', { state: t(STATE_KEYS[state]) })} shell={shell} onRetry={props.onRetry}/>
    <div id="pulls-list">
      {view.kind === 'loading' && <p className="hint">{t('common.loading')}</p>}
      {view.kind !== 'error' && rows.map(pr => <Fragment key={pr.number}>
        <PullRow pr={pr} selected={pr === detail} shell={shell} onClick={() => props.onSelect(pr !== detail && host ? { host, pr } : null)}/>
        {pr === detail && host && <PullDetail pr={pr} host={host} shell={shell}
          revision={loaded} onSelect={pr => props.onSelect({ host, pr })} onMerged={() => { props.onSelect(null); props.onRetry(); }}/>}
      </Fragment>)}
      {items.length > 0 && !items.some(matches) && <EmptyState icon="search" title={t('tabs.pulls.noMatch')} hint={t('tabs.pulls.noMatchHint')} compact/>}
    </div>
  </>;
}

function PullRow({ pr, selected, shell, onClick }: { pr: PullRequest; selected: boolean; shell: Shell; onClick: () => void }) {
  const { t } = shell;
  const glyph = pr.state === 'open' && pr.draft ? 'draft' : pr.state;
  return <HoverRow className={'pulls-row pr-row' + (selected ? ' selected' : '')} onClick={onClick} role="button" tabIndex={0} aria-expanded={selected}
    onKeyDown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); onClick(); } }} card={selected ? null : () => <DetailCard item={pr} status={t(glyph === 'draft' ? 'tooltip.draft' : STATE_KEYS[pr.state])} shell={shell} facts={[
    ['tooltip.merge', <span className="gg-chip branch">{pr.source_branch}</span>],
    ['tooltip.into', <span className="gg-chip branch">{pr.target_branch}</span>],
    ['tooltip.author', pr.author.login],
  ]}/>}>
    <span className={'pr-glyph ' + glyph}><Icon name={pr.state === 'merged' ? 'check' : pr.state === 'closed' ? 'cross' : 'ring'}/></span>
    <span className="pulls-num">#{pr.number}</span>
    <span className="pulls-title">{pr.title}</span>
  </HoverRow>;
}
