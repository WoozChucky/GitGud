import { useRef, useState } from 'react';
import { Icon } from '../../shared/Icon';
import { STATE_KEYS, type Host, type PullRequest, type PullState } from '../../shared/hosting';
import type { Shell } from '../../shared/shell';
import { Toggle } from '../../shared/Toggle';
import { useAsync } from '../../shared/useAsync';
import './rows.css';
import './focus.css';

export type FocusItem = { repo_path: string; repo_name: string; host: Host; pr: PullRequest };
type Feed = { items: FocusItem[]; notes: { repo_path: string; text: string }[] };
export type FocusFeedProps = {
  shell: Shell;
  active: boolean;
  repoPaths: string[];
  revision: number;
  /** Bump to look for news without disturbing what is shown. */
  poll: number;
  onJump: (item: FocusItem) => void;
};

/** Pull requests across every open repository. */
export function FocusFeed({ shell, active, repoPaths, revision, poll, onJump }: FocusFeedProps) {
  const { t } = shell;
  const [state, setState] = useState<PullState>('open');
  const [reload, setReload] = useState(0);
  const key = [state, revision, reload, ...repoPaths].join('\0');
  const last = useRef<{ key: string; feed: Feed } | null>(null);
  const { data, error } = useAsync(async () => {
    try {
      const feed = repoPaths.length ? await shell.invoke<Feed>('focus_prs', { profile: shell.profile, paths: repoPaths, stateFilter: state, limit: 25 }) : { items: [], notes: [] };
      return last.current = { key, feed };
    } catch (failure) {
      // Nothing new could be found out; what is on screen still holds.
      if (last.current?.key === key) return last.current;
      throw failure;
    }
  }, [key, poll], active);
  const feed = data?.key === key ? data.feed : null;

  return <div id="focus-panel">
    <div id="focus-head">
      <Toggle id="focus-state-toggle" className="focus-state" value={state} onChange={setState}
        options={(['open', 'merged', 'closed'] as const).map(value => ({ value, label: t(STATE_KEYS[value]) }))}/>
      <span className="spacer"/>
      <button className="icon-btn" id="btn-focus-refresh" title={t('common.refreshTitle')} aria-label={t('common.refreshTitle')} onClick={() => setReload(current => current + 1)}><Icon name="fetch"/></button>
    </div>
    {error !== null && <p id="focus-notice" className="hint">{error}</p>}
    {/* Notes already explain an empty feed. */}
    {feed && !feed.items.length && !feed.notes.length && <p id="focus-notice" className="hint">{t('tabs.focus.empty', { state: t(STATE_KEYS[state]) })}</p>}
    <div id="focus-notes">{feed && feed.notes.map(note => <p className="hint focus-note" key={note.repo_path}>{note.text}</p>)}</div>
    <div id="focus-list">
      {!feed && error === null && <p className="hint">{t('common.loading')}</p>}
      {feed && feed.items.map(item => <div className="pulls-row focus-row" key={item.repo_path + '#' + item.pr.number}
        title={t('tabs.focus.jumpTitle', { number: item.pr.number })} onClick={() => onJump(item)}>
        <span className="focus-repo">{item.repo_name}</span>
        <span className="pulls-num">#{item.pr.number}</span>
        <span className="pulls-title">{item.pr.title}</span>
        {item.pr.draft && <span className="pulls-badge draft">{t('tabs.pulls.badgeDraft')}</span>}
        {item.pr.state === 'merged' && <span className="pulls-badge merged">{t('tabs.pulls.badgeMerged')}</span>}
        {item.pr.state === 'closed' && <span className="pulls-badge closed">{t('tabs.pulls.badgeClosed')}</span>}
        <span className="pulls-meta hint">{item.pr.author.login + ' · ' + shell.formatTime(item.pr.updated_at)}</span>
      </div>)}
    </div>
  </div>;
}
