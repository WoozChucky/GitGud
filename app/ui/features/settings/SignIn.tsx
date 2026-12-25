import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { copyText } from '../../app/clipboard';
import { useApp } from '../../app/context';
import { Modal } from '../../shared/Modal';

type Step = { provider: string; url: string; code: string | null };
type Props = {
  /** Whose account it will be. */
  profile: string;
  service: { id: string; name: string; appUrl?: string };
  onDone: (login: string) => void;
  onClose: () => void;
  onChangeClientId: () => void;
};

/** Browser sign-in, from the first request until it is approved, cancelled or
 * failed. Closing the window stops the wait. */
export function SignIn({ profile, service, onDone, onClose, onChangeClientId }: Props) {
  const { app, t } = useApp();
  const [attempt, setAttempt] = useState(0);
  const [step, setStep] = useState<Step | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { name } = service;
  const title = t('settings.integrations.signIn', { name });

  useEffect(() => {
    const { invoke, listen } = app.backend;
    let live = true, running = false, unlisten = () => {};
    setStep(null);
    setError(null);
    void (async () => {
      try {
        unlisten = await listen<Step>('gud://sign-in', next => { if (live && next.provider === service.id) setStep(next); });
        if (!live) return unlisten();
        running = true;
        const login = await invoke<string | null>('oauth_login', { profile, provider: service.id });
        running = false;
        if (live && login !== null) onDone(login);
      } catch (reason) {
        running = false;
        if (live) setError(String(reason));
      }
    })();
    return () => {
      live = false;
      unlisten();
      if (running) invoke('oauth_cancel').catch(app.fail);
    };
  }, [attempt]);

  const openPage = async () => {
    if (step!.code) await copyText(step!.code);
    app.commands.openWeb(step!.url);
  };
  // On the body like every dialog: the settings page limits its children's
  // width. A new key per stage moves the focus to that stage's main button.
  return createPortal(<Modal key={error !== null ? 'failed' : step ? 'approve' : 'start'} overlayClass="gg-modal-overlay" cardId="sign-in" cardClass="gg-modal-card" label={title} onEscape={onClose}>
    <h3 className="gg-modal-title">{title}</h3>
    {error !== null ? <p className="gg-form-error" role="alert">{error}</p> : <>
      {step && <p className="gg-modal-msg">{t(step.code ? 'settings.integrations.approveCode' : 'settings.integrations.approve', { name })}</p>}
      {step?.code && <output id="sign-in-code">{step.code}</output>}
      <p className="hint" role="status"><span className="spinner"/>{t(step ? 'settings.integrations.waiting' : 'settings.integrations.starting', { name })}</p>
    </>}
    <div className="gg-modal-actions">
      {error !== null && <>
        <button className="btn-ghost gg-form-link" onClick={() => app.commands.openWeb(service.appUrl!)}>{t('settings.integrations.openAppSettings', { name })}</button>
        <button className="btn-ghost" onClick={onChangeClientId}>{t('settings.integrations.changeClientId')}</button>
      </>}
      <button className="btn-ghost" onClick={onClose}>{t('common.cancel')}</button>
      {error !== null ? <button data-autofocus className="btn-primary" onClick={() => setAttempt(current => current + 1)}>{t('common.retry')}</button>
        : step && <button data-autofocus className="btn-primary" onClick={() => void openPage()}>{t(step.code ? 'settings.integrations.copyAndOpen' : 'settings.integrations.openAgain', { name })}</button>}
    </div>
  </Modal>, document.body);
}
