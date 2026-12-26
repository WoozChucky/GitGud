import type { SettingsTab } from '../../app/app';
import { useApp, useAppState } from '../../app/context';
import { Icon, type IconName } from '../../shared/Icon';
import { ProfileSettings } from '../profiles/ProfileSettings';
import { AiSettings } from './AiSettings';
import { Integrations } from './Integrations';
import { EditSettings, GeneralSettings, ToolSettings } from './Preferences';
import { Remembered } from './Remembered';
import './settings.css';

const TABS: Array<{ id: SettingsTab; icon: IconName; label: string }> = [
  { id: 'profile', icon: 'person', label: 'profiles.tab' },
  { id: 'general', icon: 'sliders', label: 'settings.tabGeneral' },
  { id: 'edit', icon: 'pencil', label: 'settings.tabEdit' },
  { id: 'tools', icon: 'wrench', label: 'settings.tabTools' },
  { id: 'ai', icon: 'sparkle', label: 'settings.tabAi' },
  { id: 'integrations', icon: 'plug', label: 'settings.tabIntegrations' },
];

export function SettingsView({ tab }: { tab: SettingsTab }) {
  const { app, t } = useApp();
  const { ui, profile, profiles } = useAppState(state => state);
  const name = profiles.find(other => other.id === profile)?.name ?? '';
  const close = () => app.store.set({ settingsTab: null });
  return <div id="settings-view" onKeyDown={event => { if (event.key === 'Escape' && !event.defaultPrevented) close(); }}>
    <nav id="settings-nav" aria-label={t('repoHeader.settingsTitle')}>
      <button className="set-exit" title={t('settings.closeTitle')} autoFocus onClick={close}><Icon name="back"/>{t('settings.exit')}</button>
      <p className="set-scope">{t('profiles.settingsOf', { name })}</p>
      {TABS.map(({ id, icon, label }) => <button key={id} className={'set-tab' + (id === tab ? ' active' : '')} aria-current={id === tab ? 'page' : undefined}
        onClick={() => app.store.set({ settingsTab: id })}><Icon name={icon}/>{t(label)}</button>)}
      <button className="set-about" onClick={app.showAbout}><Icon name="info"/>{t('about.settings')}</button>
    </nav>
    {/* A new profile starts with fresh forms. */}
    <main id="settings-body" key={profile}>
      <h1>{t(TABS.find(other => other.id === tab)!.label)}</h1>
      <p className="set-applies"><Icon name="person"/>{t('profiles.appliesTo', { name })}</p>
      {ui && { profile: <ProfileSettings/>, general: <GeneralSettings/>, edit: <EditSettings/>, tools: <ToolSettings/>, ai: <AiSettings/>, integrations: <><Integrations/><Remembered/></> }[tab]}
    </main>
  </div>;
}
