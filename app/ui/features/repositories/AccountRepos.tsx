import { useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { EmptyState } from '../../shared/EmptyState';
import { Icon } from '../../shared/Icon';
import { useAsync } from '../../shared/useAsync';
import { HOST_NAMES, type HostId } from './sources';

type AccountRepo = { full_name: string; clone_url: string; private: boolean; description: string | null };
const SHOWN = 200;

const ownerOf = (repo: AccountRepo) => repo.full_name.slice(0, repo.full_name.lastIndexOf('/'));

/** What the account at one host can clone, by owner. */
export function AccountRepos({ host, disabled, picked, onPick }: { host: HostId; disabled: boolean; picked: string; onPick: (url: string) => void }) {
  const { app, t } = useApp();
  const { invoke } = app.backend;
  const revision = useAppState(state => state.revision);
  const profile = useAppState(state => state.profile);
  const [reload, setReload] = useState(0);
  const [filter, setFilter] = useState('');
  const name = HOST_NAMES[host];
  const { data, error, loading } = useAsync(async () => {
    if (!await invoke<boolean>(host + '_token_status', { profile })) return { state: 'disconnected' as const };
    // Tokens stored by earlier versions came without their organization.
    if (host === 'azure' && !await invoke<string | null>('azure_organization', { profile })) return { state: 'unnamed' as const };
    return { state: 'ready' as const, repos: await invoke<AccountRepo[]>('list_account_repos', { profile, provider: host }) };
  }, [revision, reload]);

  if (error !== null) return <><p className="gg-form-error" role="alert">{error}</p>
    <div><button type="button" onClick={() => setReload(reload + 1)}>{t('common.retry')}</button></div></>;
  if (!data) return <p className="repo-looking"><span className="spinner"/>{t('repoDialog.looking')}</p>;
  if (data.state === 'disconnected') return <EmptyState icon="plug" title={t('settings.integrations.notConnected')} hint={t('repoDialog.connectHint', { name })}
    action={{ label: t('settings.integrations.connectTo', { name }), onClick: () => app.store.set({ repoDialog: null, settingsTab: 'integrations' }) }}/>;
  if (data.state === 'unnamed') return <Organization profile={profile} onKnown={() => setReload(reload + 1)}/>;

  const text = filter.trim().toLowerCase();
  const matches = data.repos.filter(repo => repo.full_name.toLowerCase().includes(text));
  const owners = new Map<string, AccountRepo[]>();
  for (const repo of matches.slice(0, SHOWN)) owners.set(ownerOf(repo), [...owners.get(ownerOf(repo)) ?? [], repo]);
  return <>
    <div className="clone-filter"><input type="text" autoFocus spellCheck={false} placeholder={t('repoDialog.filterAccount')} aria-label={t('repoDialog.filterAccount')} value={filter} onChange={event => setFilter(event.target.value)}
      onKeyDown={event => { if (event.key === 'Enter' && !picked) event.preventDefault(); }}/>
      <button type="button" className="icon-btn" title={t('common.refreshTitle')} aria-label={t('common.refreshTitle')} aria-busy={loading} disabled={loading || disabled} onClick={() => setReload(reload + 1)}><Icon name="fetch"/></button></div>
    <div className="repo-list">
      {[...owners].map(([owner, repos]) => <section key={owner} aria-label={owner}><h3>{owner}</h3>
        {repos.map(repo => <div className={'repo-item' + (repo.clone_url === picked ? ' selected' : '')} key={repo.clone_url}>
          <button type="button" className="repo-open" aria-pressed={repo.clone_url === picked} disabled={disabled} title={repo.description ?? repo.full_name} onClick={() => onPick(repo.clone_url)}>
            <span className="repo-item-name">{repo.full_name.slice(owner.length + 1)}</span>{repo.private && <span className="badge">{t('repoDialog.private')}</span>}<span className="repo-item-path">{repo.description}</span></button></div>)}
      </section>)}
      {matches.length > SHOWN && <p className="hint">{t('repoDialog.more', { n: matches.length - SHOWN })}</p>}
      {!matches.length && <p className="hint">{t(data.repos.length ? 'empty.searchTitle' : 'repoDialog.noRepos')}</p>}
    </div>
  </>;
}

function Organization({ profile, onKnown }: { profile: string; onKnown: () => void }) {
  const { app, t } = useApp();
  const [organization, setOrganization] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  async function save() {
    if (busy || !organization.trim()) return;
    setBusy(true);
    setError(null);
    await app.backend.invoke('azure_set_organization', { profile, organization: organization.trim() }).then(onKnown, reason => { setError(String(reason)); setBusy(false); });
  }
  return <div className="clone-organization">
    <label className="gg-field"><span>{t('settings.integrations.azureOrganization')}</span>
      <span className="gg-field-row"><input type="text" autoFocus spellCheck={false} placeholder="https://dev.azure.com/contoso" value={organization} onChange={event => setOrganization(event.target.value)}
        onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); void save(); } }}/>
        <button type="button" className="btn-primary" disabled={busy || !organization.trim()} onClick={() => void save()}>{t('repoDialog.showRepos')}</button></span></label>
    <p className="hint">{t('repoDialog.organizationHint')}</p>
    {error && <p className="gg-form-error" role="alert">{error}</p>}
  </div>;
}
