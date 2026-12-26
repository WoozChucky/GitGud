import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { uiState } from '../../app/ui-state';
import { Icon } from '../../shared/Icon';
import { CommentBox, CommentList } from '../../shared/Comments';
import type { Discussion } from '../../shared/hosting';
import { EmptyState } from '../../shared/EmptyState';
import { CardHead, CardLabels, CardTime, CardUser, CardValue, HoverRow } from '../../shared/HoverCard';
import { openUrl, type Shell } from '../../shared/shell';
import { Toggle } from '../../shared/Toggle';
import { aboutTicket } from '../../shared/unsent';
import { useAsync } from '../../shared/useAsync';
import { TRACKERS, type Board, type TrackerAccount, type TrackerConfig, type TrackerIssue, type TrackerQuery } from './config';
import '../pull-requests/rows.css';
import './trackers.css';

export type TrackerPanelProps = {
  tracker: TrackerConfig['id'];
  shell: Shell;
  /** The section is expanded and visible; nothing is requested otherwise. */
  active: boolean;
  /** Bump to reload, e.g. after connecting an account. */
  revision: number;
  /** null = not loaded. */
  onCount: (count: number | null) => void;
};

type View =
  | { kind: 'loading' }
  | { kind: 'issues'; issues: TrackerIssue[] }
  | { kind: 'disconnected' }
  | { kind: 'noBoards' }
  | { kind: 'error'; message: string };

const BOARD_KEY = 'gitgud.trello.board';

export function TrackerPanel({ tracker, shell, active, revision, onCount }: TrackerPanelProps) {
  const config = TRACKERS[tracker];
  const { t } = shell;
  // Every change makes a new query object, so re-applying equal filters reloads.
  const [query, setQuery] = useState<TrackerQuery>({ mine: true, state: 'open', project: '', text: '' });
  const [project, setProject] = useState('');
  const [text, setText] = useState('');
  const [boards, setBoards] = useState<Board[]>([]);
  const [board, setBoard] = useState(() => config.hasBoards ? String(uiState.get(BOARD_KEY) ?? '') : '');
  const [view, setView] = useState<View>({ kind: 'loading' });
  const [account, setAccount] = useState<TrackerAccount | null>(null);
  const seen = useRef<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detailRevision, setDetailRevision] = useState(0);

  useEffect(() => {
    if (!active) return;
    let live = true;
    const settle = (next: View, count: number | null) => { if (live) { setView(next); onCount(count); } };
    async function load() {
      setView({ kind: 'loading' });
      const status = await shell.invoke<{ account: TrackerAccount | null }>(tracker + '_status', { profile: shell.profile });
      if (!live) return;
      const { account } = status;
      setAccount(account);
      // Another account can have another ticket with this key.
      const now = account && [account.site, account.login].join('\0');
      if (seen.current && now !== seen.current) setSelected(null);
      seen.current = now;
      if (!account) return settle({ kind: 'disconnected' }, null);
      let scope: string | null = null;
      if (config.hasBoards) {
        const found = await shell.invoke<Board[]>('trello_boards', { account });
        if (!live) return;
        setBoards(found);
        // A saved board may have been deleted since.
        scope = (found.find(item => item.id === board) ?? found[0])?.id ?? null;
        if (scope === null) return settle({ kind: 'noBoards' }, 0);
      }
      const issues = await config.list(shell, account, query, scope);
      settle({ kind: 'issues', issues }, issues.length);
      if (live) setDetailRevision(current => current + 1);
    }
    load().catch(error => settle({ kind: 'error', message: String(error) }, null));
    return () => { live = false; };
  }, [active, revision, query, board]);

  const refresh = (patch: Partial<TrackerQuery> = {}) => setQuery(current => ({ ...current, project: project.trim(), text: text.trim(), ...patch }));
  const filter = (patch: Partial<TrackerQuery>) => { setSelected(null); refresh(patch); };
  const onEnter = (event: KeyboardEvent) => { if (event.key === 'Enter') refresh(); };
  const currentBoard = boards.find(item => item.id === board) ?? boards[0];
  // Also while the list cannot be read: a comment may be under way.
  const connected = view.kind !== 'disconnected' && view.kind !== 'noBoards';

  return <div id={tracker + '-panel'}>
    <div id={tracker + '-head'}>
      {config.hasBoards
        ? <select id="trello-board" title={t('tabs.trello.boardTitle')} value={currentBoard?.id ?? ''} onChange={event => {
          uiState.set(BOARD_KEY, event.target.value);
          setSelected(null);
          setBoard(event.target.value);
        }}>{boards.map(item => <option value={item.id} key={item.id}>{item.name}</option>)}</select>
        : <Toggle id="jira-mine-toggle" className="jira-mine" value={query.mine ? 'mine' : 'all'} onChange={value => filter({ mine: value === 'mine' })}
          options={[{ value: 'mine', label: t('tabs.jira.mine') }, { value: 'all', label: t('tabs.jira.all') }]}/>}
      <Toggle id={tracker + '-state-toggle'} className={tracker + '-state'} value={query.state} onChange={state => filter({ state })} options={[
        { value: 'open', label: t(`tabs.${tracker}.stateOpen`) },
        { value: 'closed', label: t(`tabs.${tracker}.stateClosed`) },
        { value: 'all', label: t(`tabs.${tracker}.stateAll`) },
      ]}/>
      {!config.hasBoards && <input id="jira-project" type="text" placeholder={t('tabs.jira.projectPlaceholder')} spellCheck={false}
        value={project} onChange={event => setProject(event.target.value)} onKeyDown={onEnter}/>}
      <input id={tracker + '-text'} type="text" placeholder={t(`tabs.${tracker}.textPlaceholder`)} spellCheck={false}
        value={text} onChange={event => setText(event.target.value)} onKeyDown={onEnter}/>
      <span className="spacer"/>
      <button className="icon-btn" id={`btn-${tracker}-refresh`} title={t('common.refreshTitle')} aria-label={t('common.refreshTitle')} onClick={() => refresh()}><Icon name="fetch"/></button>
    </div>
    {view.kind !== 'loading' && !(view.kind === 'issues' && view.issues.length) && <div id={tracker + '-notice'}>
      {view.kind === 'error' && <EmptyState icon={config.icon} title={t('common.loadError')} hint={view.message}
        action={{ label: t('common.retry'), onClick: () => refresh() }}/>}
      {view.kind === 'disconnected' && <EmptyState icon={config.icon} title={t(`tabs.${tracker}.connect`)} hint={t(`tabs.${tracker}.needToken`)} compact
        action={{ label: t(`tabs.${tracker}.connect`), title: t(`tabs.${tracker}.connectTitle`), id: `btn-${tracker}-connect`, onClick: () => shell.openSettings('integrations') }}/>}
      {view.kind === 'noBoards' && <EmptyState icon={config.icon} title={t('tabs.trello.noBoards')} compact/>}
      {view.kind === 'issues' && <EmptyState icon={config.icon} title={t(config.keys.empty)} compact/>}
    </div>}
    <div id={tracker + '-list'}>
      {view.kind === 'loading' && <p className="hint">{t('common.loading')}</p>}
      {view.kind === 'issues' && view.issues.map(issue => <HoverRow key={issue.key} onClick={() => setSelected(issue.key === selected ? null : issue.key)}
        className={'pulls-row' + (issue.key === selected ? ' selected' : '')} card={() => <>
          <CardHead title={issue.title} number={config.showKey ? issue.key : undefined}/>
          <CardValue label={t('tooltip.status')}>{[issue.status, issue.issue_type].filter(Boolean).join(' · ')}</CardValue>
          <CardLabels labels={issue.labels} shell={shell}/>
          <CardUser user={issue.assignee} shell={shell}/>
          <CardTime label={t('tooltip.updated')} iso={issue.updated_at} shell={shell}/>
        </>}>
        {config.showKey && <span className="pulls-num jira-key">{issue.key}</span>}
        <span className="pulls-title">{issue.title}</span>
        <span className={'jira-chip ' + (config.chipClasses[issue.status_category] ?? '')}>{issue.status}</span>
      </HoverRow>)}
    </div>
    {selected !== null && connected && account && <TrackerDetail key={selected} account={account} issueKey={selected} revision={detailRevision} config={config} shell={shell}
      boardName={currentBoard?.name ?? ''} onChanged={() => refresh()}/>}
  </div>;
}

type Transition = TrackerIssue['transitions'][number];
/** Whether it leads to the same as before. The id alone does not say so. */
const isSame = (one: Transition, other: Transition) => one.id === other.id && one.name === other.name && one.to_status === other.to_status;

/** Keyed by issue, so drafts and late responses never leak into another one. */
function TrackerDetail({ account, issueKey, revision, config, shell, boardName, onChanged }: {
  account: TrackerAccount; issueKey: string; revision: number; config: TrackerConfig; shell: Shell; boardName: string; onChanged: () => void;
}) {
  const { t } = shell;
  const id = config.id;
  const [commentRevision, setCommentRevision] = useState(0);
  /** Those that were refused: it may be somewhere else already. */
  const [moves, setMoves] = useState(0);
  const { data, error } = useAsync(() => shell.invoke<TrackerIssue>(id + '_issue', { account, key: issueKey }), [revision, moves]);
  // What was there stays when it cannot be read again.
  const last = useRef<TrackerIssue | null>(null);
  if (data) last.current = data;
  const issue = last.current;
  const comments = useAsync(() => shell.invoke<Discussion>(id + '_list_comments', { account, key: issueKey }), [revision, commentRevision]);
  // Undefined until the issue is there, null when nothing is chosen.
  const [choice, setChoice] = useState<Transition | null>();
  useEffect(() => { if (data) setChoice(current => current === undefined ? data.transitions[0] ?? null : current); }, [data]);
  const [moving, setMoving] = useState(false);
  if (error !== null && !issue) return <div id={id + '-detail'}><div id={id + '-detail-head'}><p className="hint">{error}</p></div></div>;
  if (!issue) return <div id={id + '-detail'}><p className="hint">{t('common.loading')}</p></div>;

  // At first the first one is chosen, as always in a browser. From then on another
  // one never takes the place of what the user saw: it would be sent.
  const transition = choice === undefined ? issue.transitions[0] : issue.transitions.find(item => choice && isSame(item, choice));
  async function apply() {
    if (!transition) return;
    setMoving(true);
    try {
      await config.transition(shell, account, issue!.key, transition.id);
      shell.toast(config.transitionedMessage(shell, issue!, transition));
      setChoice(null); // nobody chose where it goes from there
      onChanged(); // it may have left the current filter
    } catch (failure) {
      shell.toast(String(failure), true);
      setMoves(current => current + 1);
    } finally {
      setMoving(false);
    }
  }
  async function comment(body: string) {
    try {
      await shell.invoke(id + '_add_comment', { account, key: issueKey, body });
    } catch (failure) {
      shell.toast(String(failure), true);
      return false;
    }
    shell.toast(t(`tabs.${id}.commentedOn`, { key: issueKey }));
    setCommentRevision(current => current + 1);
    return true;
  }

  return <div id={id + '-detail'}>
    {error !== null && <p className="hint" role="alert">{error}</p>}
    <div id={id + '-detail-head'}>
      {config.showKey && <span className="pulls-badge">{issue.key}</span>}
      <strong>{issue.title}</strong>
      {issue.state === 'closed' && <span className="pulls-badge closed">{t(`tabs.${id}.badgeClosed`)}</span>}
    </div>
    <div id={id + '-detail-meta'} className="hint">{config.meta(shell, issue, boardName).join(' · ')}</div>
    {issue.description?.trim() && <pre id={id + '-detail-desc'}>{issue.description}</pre>}
    <div id={id + '-transitions-row'}>
      {issue.transitions.length > 0 ? <>
        <select id={id + '-transition-select'} title={t(`tabs.${id}.applyTitle`)} value={transition?.id ?? ''}
          onChange={event => setChoice(issue.transitions.find(item => item.id === event.target.value) ?? null)}>
          {!transition && <option value="" disabled hidden>{t('common.choose')}</option>}
          {issue.transitions.map(item => <option value={item.id} key={item.id}>{config.transitionLabel(item)}</option>)}
        </select>
        <button id={`btn-${id}-transition`} title={t(`tabs.${id}.applyTitle`)} disabled={moving || !transition} onClick={() => void apply()}>{t(`tabs.${id}.apply`)}</button>
        {choice && !transition && <p className="hint choice-gone" role="status">{t('common.choiceGone')}</p>}
      </> : <span className="hint">{t(config.keys.noTransitions)}</span>}
    </div>
    <h4>{t(`tabs.${id}.comments`)}</h4>
    <CommentList id={id + '-comments'} comments={comments} emptyText={t(`tabs.${id}.noComments`)} shell={shell}/>
    <CommentBox rowId={id + '-comment-row'} inputId={id + '-comment-input'} buttonId={`btn-${id}-comment`} about={aboutTicket(account, issueKey)}
      placeholder={t(`tabs.${id}.commentPlaceholder`)} label={t(`tabs.${id}.comment`)} onSubmit={comment}/>
    <div id={id + '-detail-actions'}><button id={`btn-${id}-open`} title={t('tabs.pulls.openTitle')} onClick={() => openUrl(shell, issue.url)}>{t(config.keys.open)}</button></div>
  </div>;
}
