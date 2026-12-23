import { useEffect, useRef, useState, type FormEvent } from 'react';
import { useApp, useAppState } from '../../app/context';
import { useAsync } from '../../shared/useAsync';

type AccountRepo = { full_name: string; clone_url: string; private: boolean; description: string | null };
type Progress = { id: string; line: string; percent: number | null };

/** The folder git itself would pick: the last part of the URL. */
export function folderFor(url: string): string {
  return /([^/\\:]+?)(?:\.git)?[/\\]*$/.exec(url.trim())?.[1] ?? '';
}

export function ClonePanel() {
  const { app, t } = useApp();
  const { invoke, listen } = app.backend;
  const [url, setUrl] = useState('');
  const [parent, setParent] = useState('');
  const [name, setName] = useState<string | null>(null);
  const [filter, setFilter] = useState('');
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const job = useRef<string | null>(null);
  const revision = useAppState(state => state.revision);
  const folder = name ?? folderFor(url);

  useEffect(() => { void invoke<string>('clone_dir').then(directory => setParent(current => current || directory), () => {}); }, []);
  useEffect(() => {
    const off = listen<Progress>('gud://clone-progress', payload => { if (payload.id === job.current) setProgress(payload); });
    return () => { void off.then(stop => stop()); };
  }, []);

  // Accounts that are not connected simply contribute nothing.
  const accounts = useAsync(async () => {
    const connected = await Promise.all((['github', 'gitlab', 'codeberg'] as const).map(async provider =>
      await invoke<boolean>(provider + '_token_status').catch(() => false) ? provider : null));
    const providers = connected.filter(provider => provider !== null);
    const answers = await Promise.allSettled(providers.map(provider => invoke<AccountRepo[]>('list_account_repos', { provider })));
    return {
      connected: providers.length > 0,
      repos: answers.flatMap(answer => answer.status === 'fulfilled' ? answer.value : []),
      errors: answers.flatMap(answer => answer.status === 'rejected' ? [String(answer.reason)] : []),
    };
  }, [revision]);
  const text = filter.trim().toLowerCase();
  const repos = (accounts.data?.repos ?? []).filter(repo => repo.full_name.toLowerCase().includes(text)).slice(0, 200);

  async function clone(event: FormEvent) {
    event.preventDefault();
    if (running || !url.trim() || !parent.trim() || !folder.trim()) return;
    const id = crypto.randomUUID();
    job.current = id;
    setRunning(id);
    setProgress(null);
    setError(null);
    try {
      const path = await invoke<string>('clone_repo', { id, url: url.trim(), parent: parent.trim(), name: folder.trim() });
      app.notify(t('repoDialog.cloned', { name: folder }));
      // Closed meanwhile: the repository opens as a tab all the same.
      await app.openRepo(path);
    } catch (reason) {
      if (job.current === id) setError(String(reason));
    } finally {
      if (job.current === id) { job.current = null; setRunning(null); }
    }
  }
  function cancel() {
    if (running) void invoke('cancel_clone', { id: running }).catch(app.fail);
  }

  return <form id="clone-panel" onSubmit={event => void clone(event)}>
    <label className="gg-field"><span>{t('repoDialog.url')}</span>
      <input type="text" data-autofocus autoFocus spellCheck={false} placeholder="https://github.com/owner/repo.git" value={url} disabled={!!running} onChange={event => { setUrl(event.target.value); setName(null); }}/></label>
    <div className="clone-target">
      <label className="gg-field"><span>{t('repoDialog.parent')}</span>
        <span className="gg-field-row"><input type="text" spellCheck={false} value={parent} disabled={!!running} onChange={event => setParent(event.target.value)}/>
          <button type="button" disabled={!!running} onClick={() => void invoke<string | null>('pick_folder').then(picked => { if (picked) setParent(picked); }, app.fail)}>{t('common.browse')}</button></span></label>
      <label className="gg-field"><span>{t('repoDialog.folder')}</span><input type="text" spellCheck={false} value={folder} disabled={!!running} onChange={event => setName(event.target.value)}/></label>
    </div>
    {error && <p className="gg-form-error" role="alert">{error}</p>}
    <div className="clone-actions">
      {running && <div className="clone-progress" role="status"><progress max={100} value={progress?.percent ?? undefined}/><span className="hint">{progress?.line ?? t('repoDialog.cloning')}</span></div>}
      <span className="spacer"/>
      {running ? <button type="button" className="btn-danger" onClick={cancel}>{t('common.cancel')}</button>
        : <button type="submit" className="btn-primary" disabled={!url.trim() || !parent.trim() || !folder.trim()}>{t('repoDialog.cloneAction')}</button>}
    </div>
    <div className="clone-accounts">
      {accounts.data?.connected ? <>
        <input type="text" spellCheck={false} placeholder={t('repoDialog.filterAccount')} aria-label={t('repoDialog.filterAccount')} value={filter} onChange={event => setFilter(event.target.value)}/>
        {accounts.data.errors.map(message => <p className="gg-form-error" key={message}>{message}</p>)}
        <div className="repo-list">{repos.map(repo => <div className={'repo-item' + (repo.clone_url === url ? ' selected' : '')} key={repo.clone_url}>
          <button type="button" className="repo-open" disabled={!!running} title={repo.description ?? repo.full_name} onClick={() => { setUrl(repo.clone_url); setName(null); }}>
            <span className="repo-item-name">{repo.full_name}</span>{repo.private && <span className="badge">{t('repoDialog.private')}</span>}<span className="repo-item-path">{repo.description}</span></button></div>)}</div>
      </> : accounts.loading ? <p className="repo-looking"><span className="spinner"/>{t('common.loading')}</p>
        : <button type="button" className="btn-ghost" onClick={() => app.store.set({ repoDialog: null, settingsTab: 'integrations' })}>{t('repoDialog.connectAccount')}</button>}
    </div>
  </form>;
}
