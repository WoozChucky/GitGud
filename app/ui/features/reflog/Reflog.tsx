import { useEffect, useState } from 'react';
import { useApp } from '../../app/context';
import type { RepoState } from '../../app/workspace';
import { useAsync } from '../../shared/useAsync';
import { ReflogModal, type ReflogEntry } from './ReflogModal';

export function Reflog({ path, repo }: { path: string; repo: RepoState }) {
  const { app, t } = useApp();
  const { invoke } = app.backend;
  const [target, setTarget] = useState('');
  const [entry, setEntry] = useState<ReflogEntry | null>(null);
  const entries = useAsync(() => invoke<ReflogEntry[]>('repo_reflog', { path, target: target || null }), [path, target]);
  const diff = useAsync(() => invoke<string>('repo_diff', { path, target: 'commit:' + entry!.oid, file: null }), [path, entry?.oid], entry !== null);
  useEffect(() => { if (entries.error) app.fail(entries.error); }, [entries.error]);
  return <ReflogModal open refs={(repo.branches ?? []).map(branch => branch.name)} selectedRef={target}
    entries={entries.loading ? null : entries.data ?? []} diff={entry ? diff.error ?? diff.data : null} loadingDiff={entry !== null && diff.loading}
    labels={{
      title: t('repoHeader.reflog'), selectTitle: t('repoHeader.reflogSelectTitle'), close: t('common.close'), hint: t('tabs.reflog.hint'),
      none: t('tabs.reflog.none'), loading: t('common.loading'), noDiff: t('tabs.reflog.noDiff'),
    }}
    onClose={() => app.store.set({ reflogOpen: false })} onRefChange={ref => { setTarget(ref); setEntry(null); }} onSelectEntry={setEntry}/>;
}
