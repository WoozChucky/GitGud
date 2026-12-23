import { useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { openMenuBelow } from '../sidebar/parts';
import { newProfile } from './actions';
import { ProfileBadge } from './ProfileForm';
import './profiles.css';

export function ProfileSwitcher() {
  const { app, t } = useApp();
  const { profiles, profile, switching } = useAppState(state => state);
  const [open, setOpen] = useState(false);
  const current = profiles.find(other => other.id === profile);
  if (!current) return null;
  return <button id="profile-switcher" disabled={switching} aria-haspopup="menu" aria-expanded={open} title={t('profiles.switchTitle')} onClick={event => {
    setOpen(true);
    openMenuBelow(event.currentTarget, [
      ...profiles.map(other => ({ label: (other.id === profile ? '✓ ' : '') + other.name, onPick: () => { if (other.id !== profile) void app.switchProfile(other.id); } })),
      { label: t('profiles.manage'), sep: true, onPick: () => app.store.set({ settingsTab: 'profile' }) },
      { label: t('profiles.newItem'), onPick: () => void newProfile(app) },
    ], () => setOpen(false));
  }}><ProfileBadge profile={current}/><span className="profile-name">{current.name}</span>{switching ? <span className="spinner"/> : <Icon name="down"/>}</button>;
}
