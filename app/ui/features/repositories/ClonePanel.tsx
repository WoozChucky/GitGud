import { useEffect, useRef, useState, type FormEvent } from 'react';
import { useApp } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { AccountRepos } from './AccountRepos';
import { cloneSource, HOST_NAMES, setCloneSource, type CloneSource, type HostId } from './sources';

const SOURCES: CloneSource[] = ['url', ...Object.keys(HOST_NAMES) as HostId[]];
type Progress = { id: string; line: string; percent: number | null };

/** The folder git itself would pick: the last part of the URL. */
export function folderFor(url: string): string {
  return /([^/\\:]+?)(?:\.git)?[/\\]*$/.exec(url.trim())?.[1] ?? '';
}

export function ClonePanel() {
  const { app, t } = useApp();
  const { invoke, listen } = app.backend;
  const [source, setSource] = useState(cloneSource);
  const [url, setUrl] = useState('');
  const [parent, setParent] = useState('');
  const [name, setName] = useState<string | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const job = useRef<string | null>(null);
  const folder = name ?? folderFor(url);

  useEffect(() => { void invoke<string>('clone_dir').then(directory => setParent(current => current || directory), () => {}); }, []);
  useEffect(() => {
    const off = listen<Progress>('gud://clone-progress', payload => { if (payload.id === job.current) setProgress(payload); });
    return () => { void off.then(stop => stop()); };
  }, []);

  const pick = (next: string) => { setUrl(next); setName(null); };
  const look = (next: CloneSource) => {
    if (next === source) return;
    setCloneSource(next);
    setSource(next);
    setError(null);
    pick('');
  };

  async function clone(event: FormEvent) {
    event.preventDefault();
    if (running || !url.trim() || !parent.trim() || !folder.trim()) return;
    const id = crypto.randomUUID(), sameProfile = app.sameProfile();
    job.current = id;
    setRunning(id);
    setProgress(null);
    setError(null);
    try {
      const path = await invoke<string>('clone_repo', { id, url: url.trim(), parent: parent.trim(), name: folder.trim() });
      app.notify(t('repoDialog.cloned', { name: folder }));
      // Closed meanwhile: the repository opens as a tab all the same. In
      // another profile it does not, but waits among the recent ones of its own.
      await app.switched();
      if (sameProfile()) await app.openRepo(path);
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
    <nav className="clone-sources" aria-label={t('repoDialog.source')}>{SOURCES.map(value =>
      <button key={value} type="button" className={value === source ? 'active' : ''} aria-current={value === source} disabled={!!running} onClick={() => look(value)}>
        <Icon name={value === 'url' ? 'globe' : 'cloud'}/>{value === 'url' ? 'URL' : HOST_NAMES[value]}</button>)}</nav>
    <div className="clone-main">
      <div className="clone-from">{source === 'url' ? <label className="gg-field"><span>{t('repoDialog.url')}</span>
        <input type="text" data-autofocus autoFocus spellCheck={false} placeholder="https://github.com/owner/repo.git" value={url} disabled={!!running} onChange={event => pick(event.target.value)}/></label>
        : <AccountRepos key={source} host={source} disabled={!!running} picked={url} onPick={pick}/>}</div>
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
    </div>
  </form>;
}
