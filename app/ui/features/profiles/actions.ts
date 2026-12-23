import type { App } from '../../app/app';
import { openForm } from '../overlays/overlays';
import { PROFILE_COLORS } from './ProfileForm';

export function newProfile(app: App): Promise<boolean> {
  const { t } = app;
  const { profiles } = app.store.get();
  const color = PROFILE_COLORS.find(candidate => !profiles.some(profile => profile.color === candidate)) ?? PROFILE_COLORS[0];
  return openForm({
    title: t('profiles.new'), message: t('profiles.newHint'), confirmLabel: t('profiles.create'),
    fields: [
      { name: 'name', label: t('profiles.name'), placeholder: t('profiles.namePlaceholder'), required: true },
      { name: 'git_name', label: t('profiles.gitName'), placeholder: t('profiles.gitDefault') },
      { name: 'git_email', label: t('profiles.gitEmail'), placeholder: t('profiles.gitDefault'), hint: t('profiles.identityHint') },
    ],
    submit: async values => {
      await app.createProfile({ name: String(values.name).trim(), color, git_name: String(values.git_name).trim(), git_email: String(values.git_email).trim() });
      return null;
    },
  }, t);
}
