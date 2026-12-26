import { useEffect, useRef, useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import type { Notice } from '../../app/notices';
import { useStore } from '../../app/store';
import { Icon, type IconName } from '../../shared/Icon';
import type { Translate } from '../../shared/shell';
import { Toggle } from '../../shared/Toggle';
import './notices.css';

const ICONS: Record<Notice['kind'], IconName> = { update: 'pull', commits: 'commit', pull: 'pulls', pulls: 'pulls', issue: 'ring', issues: 'ring', kept: 'stash', error: 'cross', native: 'sparkle' };

function textOf(notice: Notice, t: Translate): string {
  switch (notice.kind) {
    case 'update': return t('notices.update', { version: notice.version });
    case 'commits': return t(notice.count === 1 ? 'notices.commit' : 'notices.commits', { count: notice.count, upstream: notice.upstream });
    case 'pull': case 'issue': return t('notices.' + notice.kind, { number: notice.number, title: notice.title, author: notice.author });
    case 'pulls': case 'issues': return t('notices.' + notice.kind, { count: notice.count });
    case 'kept': return t('notices.kept');
    case 'error': return notice.text;
    case 'native': return t('interface.offerTitle');
  }
}

/** Shows how much is unread, and opens the list. */
export function NoticeBell() {
  const { app, t } = useApp();
  const unread = useStore(app.notices.store, state => state.items.filter(item => !item.read).length);
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const onPress = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) setOpen(false); };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return;
      event.preventDefault();
      setOpen(false);
      button.current?.focus();
    };
    window.addEventListener('pointerdown', onPress, true);
    window.addEventListener('keydown', onKey);
    return () => { window.removeEventListener('pointerdown', onPress, true); window.removeEventListener('keydown', onKey); };
  }, [open]);
  const label = unread ? t('notices.bell', { n: unread }) : t('notices.title');
  return <div id="notice-bell" ref={root}>
    <button ref={button} className="icon-btn" title={label} aria-label={label} aria-expanded={open} aria-haspopup="dialog" onClick={() => setOpen(!open)}>
      <Icon name="bell"/>{unread > 0 && <span className="notice-count">{unread > 99 ? '99+' : unread}</span>}</button>
    {open && <NoticeList onClose={() => setOpen(false)}/>}
  </div>;
}

function NoticeList({ onClose }: { onClose: () => void }) {
  const { app, t } = useApp();
  const { notices } = app;
  const items = useStore(notices.store, state => state.items);
  const update = useAppState(state => state.update);
  const [filter, setFilter] = useState<'all' | 'unread'>('all');
  const shown = filter === 'all' ? items : items.filter(item => !item.read);
  const leads = (notice: Notice) => notice.kind === 'update' ? notice.version === update?.version : notice.kind !== 'error' && notice.kind !== 'kept';
  const action = (label: string, icon: IconName, onClick: () => void, disabled = false) =>
    <button className="icon-btn" title={label} aria-label={label} disabled={disabled} onClick={onClick}><Icon name={icon}/></button>;

  return <section id="notices" role="dialog" aria-label={t('notices.title')}>
    <header>
      <strong>{t('notices.title')}</strong>
      <Toggle id="notice-filter" className="notice-filter" value={filter} onChange={setFilter}
        options={[{ value: 'all', label: t('notices.all') }, { value: 'unread', label: t('notices.unread') }]}/>
      <span className="spacer"/>
      {action(t('notices.readAll'), 'check', () => notices.setRead(true), items.every(item => item.read))}
      {action(t('notices.clear'), 'trash', notices.clear, !items.length)}
      {action(t('notices.settings'), 'sliders', () => { onClose(); app.store.set({ settingsTab: 'general' }); })}
    </header>
    {shown.length ? <ul>{shown.map(notice => {
      const body = <>
        <span className="notice-head"><span className="notice-from">{notice.kind === 'error' ? t('notices.error') : 'repo' in notice ? notice.repo : 'GitGud'}</span>
          <time title={new Date(notice.at).toLocaleString()}>{app.formatTime(notice.at / 1000)}</time></span>
        <span className="notice-text">{textOf(notice, t)}</span>
        {notice.kind === 'kept' && <button className="notice-action" title={t('notices.bringBackTitle')}
          onClick={() => { notices.setRead(true, item => item.id === notice.id); onClose(); void app.bringBack(notice.path, notice.copy); }}>{t('notices.bringBack')}</button>}
      </>;
      return <li key={notice.id} className={'notice ' + notice.kind + (notice.read ? '' : ' unread')}>
        <Icon name={ICONS[notice.kind]}/>
        {leads(notice) ? <button className="notice-body" onClick={() => { onClose(); void app.openNotice(notice); }}>{body}</button> : <div className="notice-body">{body}</div>}
        {action(t(notice.read ? 'notices.markUnread' : 'notices.markRead'), notice.read ? 'eyeOff' : 'eye', () => notices.setRead(!notice.read, item => item.id === notice.id))}
        {action(t('common.delete'), 'trash', () => notices.remove(notice.id))}
      </li>;
    })}</ul> : <p className="hint">{t(items.length ? 'notices.noneUnread' : 'notices.none')}</p>}
  </section>;
}
