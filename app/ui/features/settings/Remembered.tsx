import { useState } from 'react';
import { useApp, useAppState } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { useAsync } from '../../shared/useAsync';
import { Section } from './parts';

type Entry = { kind: 'u' | 'pw' | 'p'; target: string };

/** What the active profile answers git with by itself. Never the secrets. */
export function Remembered() {
  const { app, t } = useApp();
  const profile = useAppState(state => state.profile);
  const [revision, setRevision] = useState(0);
  const { data } = useAsync(async () => (await app.backend.invoke<{ remembered?: Entry[] }>('get_settings')).remembered ?? [], [revision]);
  if (!data) return null;
  const forget = ({ kind, target }: Entry) => app.backend.invoke('forget_credential', { profile, kind, target })
    .then(() => setRevision(current => current + 1), app.fail);
  return <Section id="remembered" title={t('settings.remembered.title')} hint={t('settings.remembered.hint')}>
    {data.map(entry => <div className="set-card" key={entry.kind + ' ' + entry.target}>
      <Icon name="person"/>
      <div className="set-card-main"><strong title={entry.target}>{entry.target}</strong><span className="hint">{t('settings.remembered.kind.' + entry.kind)}</span></div>
      <button aria-label={t('settings.remembered.forgetOne', { target: entry.target })} onClick={() => void forget(entry)}>{t('settings.remembered.forget')}</button>
    </div>)}
    {data.length === 0 && <p className="hint">{t('settings.remembered.none')}</p>}
  </Section>;
}
