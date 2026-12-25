import { useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { azureTokens } from '../../app/links';
import { Icon, type IconName } from '../../shared/Icon';
import { useAsync } from '../../shared/useAsync';
import { setCloneSource, type HostId } from '../repositories/sources';
import { confirmDialog, openForm, promptDialog } from '../overlays/overlays';
import type { FormField, FormValues } from '../overlays/FormDialog';
import { Section } from './parts';
import { SignIn } from './SignIn';

type Service = {
  id: 'github' | 'gitlab' | 'bitbucket' | 'azure' | 'codeberg' | 'jira' | 'trello';
  name: string;
  /** Where a token is made; for some hosts that depends on the form. */
  tokenUrl: string | ((values: FormValues) => string);
  /** Where an OAuth app is registered; only these offer browser sign-in. */
  appUrl?: string;
};
const HOSTS: Service[] = [
  { id: 'github', name: 'GitHub', tokenUrl: 'https://github.com/settings/tokens', appUrl: 'https://github.com/settings/developers' },
  { id: 'gitlab', name: 'GitLab', tokenUrl: 'https://gitlab.com/-/user_settings/personal_access_tokens', appUrl: 'https://gitlab.com/-/user_settings/applications' },
  { id: 'bitbucket', name: 'Bitbucket', tokenUrl: 'https://id.atlassian.com/manage-profile/security/api-tokens' },
  { id: 'azure', name: 'Azure DevOps', tokenUrl: values => azureTokens(String(values.organization)) },
  { id: 'codeberg', name: 'Codeberg', tokenUrl: 'https://codeberg.org/user/settings/applications' },
];
const TRACKERS: Service[] = [
  { id: 'jira', name: 'Jira', tokenUrl: 'https://id.atlassian.com/manage-profile/security/api-tokens' },
  { id: 'trello', name: 'Trello', tokenUrl: 'https://trello.com/app-key' },
];
type Pair = { github: string | null; gitlab: string | null };

/** Whether two addresses are one server: the case of the host, the usual port
 * and a slash at the end do not matter. */
function sameServer(one: string, other: string): boolean {
  const plain = (address: string) => {
    try { return new URL(address.trim()).href.replace(/\/+$/, ''); } catch { return address.trim(); }
  };
  return plain(one) === plain(other);
}

/** Accounts of the active profile. Tokens go to the OS credential store. */
export function Integrations() {
  const { app, t } = useApp();
  const { invoke } = app.backend;
  // Kept by the dialogs opened from here, also when another one is chosen.
  const profile = useAppState(state => state.profile);
  const revision = useAppState(state => state.revision);
  const [signingIn, setSigningIn] = useState<Service | null>(null);
  const { data } = useAsync(async () => {
    const [connected, servers, clients, jira, trello] = await Promise.all([
      Promise.all([...HOSTS, ...TRACKERS].map(async ({ id }) => [id, await invoke<boolean>(id + '_token_status', { profile })] as const)),
      invoke<Pair>('hosting_servers', { profile }), invoke<Pair>('oauth_client_ids', { profile }),
      invoke<{ site_url: string | null; email: string | null }>('jira_status', { profile }), invoke<{ api_key: string | null }>('trello_status', { profile }),
    ]);
    return { connected: Object.fromEntries(connected) as Record<Service['id'], boolean>, servers, clients, jira, trello };
  }, [revision]);
  if (!data) return <p className="hint">{t('common.loading')}</p>;
  const changed = () => {
    if (app.store.get().switching) return; // the page of the other profile loads anew
    app.accountsChanged();
  };

  /** The Azure DevOps organization used last, or that of the open repository. */
  async function organization(): Promise<string> {
    const known = await invoke<string | null>('azure_organization', { profile }).catch(() => null);
    if (known) return known;
    const { active } = app.workspace.store.get();
    if (!active) return '';
    const at = await invoke<{ provider: string | null; repo: { owner: string } | null }>('integrations_status', { profile, path: active }).catch(() => null);
    return at?.provider === 'azure-devops' && at.repo ? at.repo.owner.split('/')[0] : '';
  }
  async function connect(service: Service) {
    // The token is typed for the server that shows now.
    const server = service.id === 'github' || service.id === 'gitlab' ? data!.servers[service.id] : null;
    const token: FormField = { name: 'token', label: t(`settings.integrations.${service.id}Token`), type: 'password', required: true };
    const fields: FormField[] = service.id === 'jira' ? [
      { name: 'site', label: t('settings.integrations.jiraSite'), value: data!.jira.site_url ?? '', placeholder: 'https://acme.atlassian.net', required: true },
      { name: 'email', label: t('settings.integrations.jiraEmail'), value: data!.jira.email ?? '', hint: t('settings.integrations.jiraEmailHint') }, token,
    ] : service.id === 'trello' ? [{ name: 'key', label: t('settings.integrations.trelloKey'), value: data!.trello.api_key ?? '', required: true }, token]
      : service.id === 'azure' ? [{ name: 'organization', label: t('settings.integrations.azureOrganization'), value: await organization(), placeholder: 'https://dev.azure.com/contoso', hint: t('settings.integrations.azureOrganizationHint'), required: true }, token] : [token];
    void openForm({
      title: t('settings.integrations.connectTo', { name: service.name }), message: t(`settings.integrations.${service.id}Hint`), fields, confirmLabel: t('settings.integrations.connect'),
      link: { label: t(`settings.integrations.${service.id}CreateToken`), open: values => app.commands.openWeb(typeof service.tokenUrl === 'string' ? service.tokenUrl : service.tokenUrl(values)) },
      submit: async values => {
        const secret = String(values.token).trim();
        const login = await invoke<string>(service.id + '_connect', service.id === 'jira' ? { profile, siteUrl: String(values.site).trim(), email: String(values.email).trim(), token: secret }
          : service.id === 'trello' ? { profile, apiKey: String(values.key).trim(), token: secret }
          : service.id === 'azure' ? { profile, organization: String(values.organization).trim(), token: secret }
          : service.id === 'github' || service.id === 'gitlab' ? { profile, server, token: secret } : { profile, token: secret });
        app.notify(t('settings.integrations.connectedTo', { name: service.name, login }));
        changed();
        return null;
      },
    }, t);
  }
  async function disconnect(service: Service) {
    if (!await confirmDialog({ title: t('settings.integrations.disconnectTitle', { name: service.name }), message: t('settings.integrations.disconnectHint'), confirmLabel: t('settings.integrations.disconnect'), danger: true }, t)) return;
    await invoke(service.id + '_disconnect', { profile }).catch(app.fail);
    changed();
  }
  async function signIn(service: Service, id: string | null, change = false) {
    if (!id || change) {
      const ready = await openForm({
        title: t('settings.integrations.signIn', { name: service.name }), message: t(`settings.integrations.${service.id}OAuthHint`),
        fields: [{ name: 'id', label: t('settings.integrations.clientId'), value: id ?? '', required: true }], confirmLabel: t('common.continue'),
        link: { label: t('settings.integrations.createOAuthApp'), open: () => app.commands.openWeb(service.appUrl!) },
        submit: async values => { await invoke('oauth_set_client_id', { profile, provider: service.id, id: String(values.id).trim() }); return null; },
      }, t);
      if (!ready) return;
      changed();
    }
    setSigningIn(service);
  }
  async function setServer(service: Service, current: string | null) {
    const url = await promptDialog({ title: t('settings.integrations.serverLabel'), message: t('settings.integrations.serverHint'), value: current ?? '', placeholder: 'https://git.corp.example' }, t);
    if (url === null || sameServer(url, current ?? '')) return;
    if (data!.connected[service.id] && !await confirmDialog({
      title: t('settings.integrations.serverChange', { name: service.name }), message: t('settings.integrations.serverChangeHint'), confirmLabel: t('common.continue'), danger: true,
    }, t)) return;
    await invoke('hosting_set_server', { profile, provider: service.id, url: url.trim() })
      .then(() => app.notify(t(url.trim() ? 'settings.integrations.serverSaved' : 'settings.integrations.serverCleared')), app.fail);
    changed(); // also after a failure: the token may be gone
  }

  const card = (service: Service) => {
    const connected = data.connected[service.id];
    const oauth = service.appUrl ? { client: data.clients[service.id as keyof Pair], server: data.servers[service.id as keyof Pair] } : null;
    const host = HOSTS.includes(service);
    const detail = oauth?.server ?? (service.id === 'jira' && connected ? data.jira.site_url : null);
    return <div className="set-card" key={service.id}>
      <Icon name={(service.id === 'jira' || service.id === 'trello' ? service.id : 'cloud') as IconName}/>
      <div className="set-card-main"><strong>{service.name}</strong>
        <span className={connected ? 'connected' : 'hint'}>{t(connected ? 'settings.integrations.connected' : 'settings.integrations.notConnected')}{detail && <span className="hint"> · {detail}</span>}</span></div>
      {oauth && <button className="btn-ghost" onClick={() => void setServer(service, oauth.server)}>{t('settings.integrations.server')}</button>}
      {/* The browser signs in at the public server only. */}
      {!connected && oauth && !oauth.server && <button onClick={() => void signIn(service, oauth.client)}>{t('settings.integrations.browser')}</button>}
      {connected && host && <button onClick={() => { setCloneSource(service.id as HostId); app.store.set({ repoDialog: 'clone' }); }}>{t('repoDialog.cloneButton')}</button>}
      {connected ? <button className="btn-danger" onClick={() => void disconnect(service)}>{t('settings.integrations.disconnect')}</button>
        : <button className="btn-primary" onClick={() => void connect(service)}>{t('settings.integrations.connect')}</button>}
    </div>;
  };
  return <>
    <Section title={t('settings.integrations.hosting')}>{HOSTS.map(card)}</Section>
    <Section title={t('settings.integrations.trackers')}>{TRACKERS.map(card)}</Section>
    {signingIn && <SignIn key={signingIn.id} profile={profile} service={signingIn} onClose={() => { setSigningIn(null); changed(); }}
      onDone={login => {
        app.notify(t('settings.integrations.connectedTo', { name: signingIn.name, login }));
        setSigningIn(null);
        changed();
      }}
      onChangeClientId={() => {
        setSigningIn(null);
        void signIn(signingIn, data.clients[signingIn.id as keyof Pair], true);
      }}/>}
  </>;
}
