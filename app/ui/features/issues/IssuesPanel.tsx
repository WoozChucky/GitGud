import { useEffect, useState } from 'react';
import { DetailCard } from '../../shared/DetailCard';
import { EmptyState } from '../../shared/EmptyState';
import { HoverRow } from '../../shared/HoverCard';
import { STATE_KEYS, type Host, type Issue } from '../../shared/hosting';
import { Icon } from '../../shared/Icon';
import { matchesQuery, repoKey, RepoItemsNotice, useRepoItems } from '../../shared/repoItems';
import type { Shell } from '../../shared/shell';
import { Toggle } from '../../shared/Toggle';
import { IssueDialog } from './IssueDialog';
import '../pull-requests/rows.css';
import './issues.css';

const LIMIT = 100;

export type IssuesPanelProps = {
  shell: Shell;
  repoPath: string;
  /** The section is expanded and visible; nothing is requested otherwise. */
  active: boolean;
  revision: number;
  poll: number;
  onCount: (count: number | null) => void;
  /** Starts work on an issue, on a branch named after it. */
  onCreateBranch: (name: string) => void;
};

/** Issues of the repository's host; for Azure DevOps, the project's work items. */
export function IssuesPanel(props: IssuesPanelProps) {
  const { t } = props.shell;
  const [state, setState] = useState<Issue['state']>('open');
  const [search, setSearch] = useState('');
  const [reload, setReload] = useState(0);
  const onReload = () => setReload(current => current + 1);
  return <div id="issues-panel">
    <div id="issues-head">
      <Toggle id="issues-state-toggle" className="issues-state" value={state} onChange={setState}
        options={(['open', 'closed'] as const).map(value => ({ value, label: t(STATE_KEYS[value]) }))}/>
      <span className="spacer"/>
      <button className="icon-btn" id="btn-issues-refresh" title={t('common.refreshTitle')} aria-label={t('common.refreshTitle')} onClick={onReload}><Icon name="fetch"/></button>
    </div>
    <RepoIssues key={props.repoPath + '\0' + state} {...props} {...{ state, search, onReload }} revision={props.revision + reload} onSearch={setSearch}/>
  </div>;
}

function RepoIssues({ shell, repoPath, active, state, search, revision, poll, onSearch, onReload, onCount, onCreateBranch }: IssuesPanelProps & {
  state: Issue['state']; search: string; onSearch: (search: string) => void; onReload: () => void;
}) {
  const { t } = shell;
  const { view, host, loaded } = useRepoItems<Issue>({ shell, command: 'repo_issues', repoPath, state, limit: LIMIT, active, revision, poll, onCount });
  const [opened, setOpened] = useState<{ host: Host; issue: Issue } | null>(null);
  // `origin` can be another repository by now: the same number is another issue
  // there. Only a click opens one.
  const isElsewhere = opened !== null && host !== null && repoKey(opened.host) !== repoKey(host);
  const selected = isElsewhere ? null : opened?.issue ?? null;
  useEffect(() => { if (isElsewhere) setOpened(null); }, [isElsewhere]);
  const items = view.kind === 'items' ? view.items : [];
  useEffect(() => {
    if (!selected || !host || view.kind !== 'items') return;
    const show = (issue: Issue) => {
      if (issue.state !== selected.state) shell.toast(t(issue.state === 'closed' ? 'tabs.issues.nowClosed' : 'tabs.issues.nowOpen', { number: issue.number }));
      setOpened(current => current && { ...current, issue });
    };
    const is = (issue: Issue) => issue.number === selected.number;
    const listed = items.find(is);
    if (listed) return show(listed);
    if (selected.state !== state) return;
    // Somebody may have closed it. When it is not among those either, nobody
    // knows what became of it.
    let live = true;
    shell.invoke<Issue[]>('repo_issues', { host, stateFilter: state === 'open' ? 'closed' : 'open', limit: LIMIT })
      .then(others => { const other = others.find(is); if (live && other) show(other); }, () => {});
    return () => { live = false; };
  }, [loaded, selected?.number]);
  const found = items.filter(issue => matchesQuery(search, '#' + issue.number, issue.title, issue.author.login,
    issue.kind ?? '', issue.status ?? '', ...issue.assignees.map(user => user.login), ...issue.labels.map(label => label.name)));

  return <>
    {items.length > 0 && <input id="issues-search" type="text" autoComplete="off" spellCheck={false} placeholder={t('tabs.issues.searchPh')}
      value={search} onChange={event => onSearch(event.target.value)}/>}
    <RepoItemsNotice id="issues" icon="ring" view={view} empty={t('tabs.issues.noIssues', { state: t(STATE_KEYS[state]) })} shell={shell} onRetry={onReload}/>
    <div id="issues-list">
      {view.kind === 'loading' && <p className="hint">{t('common.loading')}</p>}
      {found.map(issue => <IssueRow key={issue.number} issue={issue} shell={shell} onClick={() => { if (host) setOpened({ host, issue }); }}/>)}
      {items.length > 0 && !found.length && <EmptyState icon="search" title={t('tabs.pulls.noMatch')} hint={t('tabs.pulls.noMatchHint')} compact/>}
      {items.length >= LIMIT && <p className="hint issues-limit">{t('tabs.issues.limited', { n: LIMIT })}</p>}
    </div>
    {selected && host && <IssueDialog key={selected.number} issue={items.find(issue => issue.number === selected.number) ?? selected}
      {...{ shell, host, revision: loaded }} onClose={() => setOpened(null)}
      onCreateBranch={() => { setOpened(null); onCreateBranch(issueBranch(selected)); }}/>}
  </>;
}

function IssueRow({ issue, shell, onClick }: { issue: Issue; shell: Shell; onClick: () => void }) {
  return <HoverRow className={'pulls-row issue-row' + (issue.state === 'closed' ? ' row-closed' : '')} role="button" tabIndex={0} onClick={onClick}
    onKeyDown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); onClick(); } }} card={() => <DetailCard item={issue} status={issueStatus(issue, shell)} shell={shell} facts={[
      ['tabs.issues.assignees', issue.assignees.map(user => user.login).join(', ') || shell.t('tooltip.unassigned')],
      ['tabs.issues.reporter', issue.author.login],
    ]}/>}>
    <span className="pulls-num">#{issue.number}</span>
    <span className="pulls-title">{issue.title}</span>
  </HoverRow>;
}

/** "Bug · Active" where the host has types and states of its own, else "Open". */
export const issueStatus = (issue: Issue, shell: Shell) =>
  [issue.kind, issue.status || shell.t(STATE_KEYS[issue.state])].filter(Boolean).join(' · ');

/** `1275-crash-when-opening`, cut at a word. */
export function issueBranch({ number, title }: Pick<Issue, 'number' | 'title'>): string {
  const words = title.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  let name = String(number);
  for (const word of words) {
    if (name.length + word.length > 50) break;
    name += '-' + word;
  }
  return name;
}
