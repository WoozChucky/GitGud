import { useApp, useAppState } from '../../app/context';
import type { Profile, ProfileDraft } from '../../app/app';
import { Icon } from '../../shared/Icon';
import { confirmDialog } from '../overlays/overlays';
import { Row, Section, TextSetting } from '../settings/parts';
import { newProfile } from './actions';
import { PROFILE_COLORS, ProfileBadge } from './ProfileForm';

export function ProfileSettings() {
  const { app, t } = useApp();
  const { profiles, profile: active } = useAppState(state => state);
  const current = profiles.find(profile => profile.id === active);
  if (!current) return null;
  const save = (patch: Partial<ProfileDraft>) => {
    const { id, ...draft } = current;
    void app.updateProfile(id, { ...draft, ...patch }).catch(app.fail);
  };
  const remove = async (profile: Profile) => {
    if (await confirmDialog({ title: t('profiles.deleteTitle', { name: profile.name }), message: t('profiles.deleteHint'), confirmLabel: t('common.delete'), danger: true }, t)) {
      await app.deleteProfile(profile.id).catch(app.fail);
    }
  };
  return <>
    <Section title={t('profiles.current')} hint={t('profiles.scopeHint')}>
      <Row label={t('profiles.name')}><TextSetting label={t('profiles.name')} value={current.name} onSave={name => { if (name) save({ name }); }}/></Row>
      <div className="set-row"><span>{t('profiles.color')}</span><span className="set-control profile-colors" role="radiogroup" aria-label={t('profiles.color')}>
        {PROFILE_COLORS.map((color, index) => <button key={color} role="radio" aria-checked={current.color === color} aria-label={`${t('profiles.color')} ${index + 1}`} style={{ background: color }} onClick={() => save({ color })}/>)}
      </span></div>
    </Section>
    <Section title={t('profiles.identity')} hint={t('profiles.identityHint')}>
      <Row label={t('profiles.gitName')}><TextSetting label={t('profiles.gitName')} value={current.git_name} placeholder={t('profiles.gitDefault')} onSave={git_name => save({ git_name })}/></Row>
      <Row label={t('profiles.gitEmail')}><TextSetting label={t('profiles.gitEmail')} value={current.git_email} placeholder={t('profiles.gitDefault')} onSave={git_email => save({ git_email })}/></Row>
    </Section>
    <Section title={t('profiles.all')}>
      {profiles.map(profile => <div className="set-card" key={profile.id}>
        <ProfileBadge profile={profile}/>
        <div className="set-card-main"><strong>{profile.name}</strong>{profile.git_email && <span className="hint">{profile.git_email}</span>}</div>
        {profile.id === active ? <span className="badge">{t('profiles.active')}</span> : <>
          <button onClick={() => void app.switchProfile(profile.id)}>{t('profiles.switch')}</button>
          {profile.id !== 'default' && <button className="icon-btn" title={t('common.delete')} aria-label={t('common.delete')} onClick={() => void remove(profile)}><Icon name="trash"/></button>}
        </>}
      </div>)}
      <div className="set-actions"><button onClick={() => void newProfile(app)}>{t('profiles.newItem')}</button></div>
    </Section>
  </>;
}
