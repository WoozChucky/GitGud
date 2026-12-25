import { useEffect, useRef, useState } from 'react';
import { EmptyState } from './EmptyState';
import type { IconName } from './Icon';
import type { Host, PullState } from './hosting';
import { PROVIDERS, type Provider } from './providers';
import type { Shell } from './shell';

export type HostStatus = { provider: Provider | null; repo: { owner: string; name: string } | null; has_token: boolean; host: Host | null };
export type RepoItems<T> =
  | { kind: 'loading' }
  | { kind: 'noOrigin' }
  | { kind: 'disconnected'; provider: Provider; repo: HostStatus['repo'] }
  | { kind: 'error'; message: string }
  | { kind: 'items'; items: T[] };

/** Loads what the host of a repository lists. Mount it keyed by repo and
 * filter, so a late response is dropped with its instance.
 *
 * `revision` reloads visibly. `poll` looks for news in the background: the
 * list stays as it is until the answer arrives, and also when none does. */
export function useRepoItems<T>({ shell, command, repoPath, state, limit, active, revision, poll, onCount }: {
  shell: Shell; command: string; repoPath: string; state: PullState; limit: number;
  active: boolean; revision: number; poll: number;
  /** null = not loaded. */
  onCount: (count: number | null) => void;
}) {
  const [view, setView] = useState<RepoItems<T>>({ kind: 'loading' });
  const [host, setHost] = useState<Host | null>(null);
  const [loaded, setLoaded] = useState(0);
  const shown = useRef(revision);

  useEffect(() => { onCount(null); }, []);
  useEffect(() => {
    if (!active) return;
    let live = true;
    const quiet = view.kind === 'items' && shown.current === revision;
    shown.current = revision;
    const settle = (next: RepoItems<T>) => {
      if (!live) return;
      setView(next);
      onCount(next.kind === 'items' ? next.items.length : null);
    };
    async function load() {
      if (!quiet) setView({ kind: 'loading' });
      const status = await shell.invoke<HostStatus>('integrations_status', { profile: shell.profile, path: repoPath });
      if (!live) return;
      const { host } = status;
      // The items on screen stay with the account they were loaded with.
      if (!quiet || !host) setHost(host);
      if (!status.provider) return settle({ kind: 'noOrigin' });
      if (!host) return settle({ kind: 'disconnected', provider: status.provider, repo: status.repo });
      const items = await shell.invoke<T[]>(command, { host, stateFilter: state, limit });
      if (!live) return;
      setHost(host);
      settle({ kind: 'items', items });
      setLoaded(current => current + 1);
    }
    load().catch(error => { if (!quiet) settle({ kind: 'error', message: String(error) }); });
    return () => { live = false; };
  }, [active, revision, poll]);

  /** `loaded` counts finished loads; `host` is null until connected. */
  return { view, host, loaded };
}

/** Which repository it is, whoever looks at it. Hosts do not tell capital
 * letters from small ones. */
export const repoKey = ({ provider, server, repo }: Host) => [provider, server, repo.owner.toLowerCase(), repo.name.toLowerCase()].join('\0');

export const matchesQuery = (search: string, ...values: string[]) => values.join(' ').toLowerCase().includes(search.trim().toLowerCase());

/** Why there is no list to show, and what to do about it. */
export function RepoItemsNotice({ id, icon, view, empty, shell, onRetry }: {
  id: string; icon: IconName; view: RepoItems<unknown>; empty: string; shell: Shell; onRetry: () => void;
}) {
  const { t } = shell;
  let notice = null;
  if (view.kind === 'noOrigin') {
    notice = <EmptyState icon="remote" title={t('tabs.pulls.emptyNoOrigin')} hint={t('tabs.pulls.noOrigin')} compact/>;
  } else if (view.kind === 'error') {
    notice = <EmptyState icon={icon} title={t('common.loadError')} hint={view.message} action={{ label: t('common.retry'), onClick: onRetry }}/>;
  } else if (view.kind === 'disconnected') {
    const keys = PROVIDERS[view.provider];
    notice = <EmptyState icon={icon} title={t(keys.connectTitle)} hint={t(keys.needToken, view.repo ?? {})} action={{
      label: t(keys.connect), title: t('tabs.pulls.connectTitle'), id: `btn-${id}-connect`, onClick: () => shell.openSettings('integrations'),
    }}/>;
  } else if (view.kind === 'items' && !view.items.length) {
    notice = <EmptyState icon={icon} title={empty} compact/>;
  }
  return notice && <div id={id + '-notice'}>{notice}</div>;
}
