import { FEATURE_REQUEST, PROJECT, WEBSITE } from '../../app/links';
import { Icon, type IconName } from '../../shared/Icon';
import { Modal } from '../../shared/Modal';
import type { Translate } from '../../shared/shell';
import './dialog.css';
import './about.css';

export type AboutInfo = { version: string; system: string };

export function About({ info, t, onLink, onReport, onClose }: { info: AboutInfo | null; t: Translate; onLink: (url: string) => void; onReport: () => void; onClose: () => void }) {
  const links: Array<[IconName, string, string]> = [
    ['bug', 'problem', PROJECT + '/issues/new'],
    ['idea', 'feature', FEATURE_REQUEST],
    ['globe', 'website', WEBSITE],
    ['code', 'source', PROJECT],
  ];
  return <Modal overlayClass="gg-modal-overlay" cardId="about" cardClass="gg-modal-card" label={t('about.title')} onEscape={onClose} onBackdrop={onClose}>
    <header>
      <svg viewBox="0 0 128 128" aria-hidden="true"><g fill="none" stroke="currentColor" strokeWidth="7"><path d="M64 36v56"/><path d="M64 74c18 0 29-10 31-31"/></g>
        <g fill="currentColor"><circle cx="64" cy="36" r="9"/><circle cx="64" cy="64" r="8"/><circle cx="64" cy="92" r="9"/><circle cx="95" cy="43" r="8"/></g></svg>
      <div><h3>GitGud{info && ' ' + info.version}</h3><p>{info?.system}</p></div>
    </header>
    <div className="about-links">
      {links.map(([icon, name, url]) => <button type="button" key={name} title={url.split('?')[0]} onClick={() => name === 'problem' ? onReport() : onLink(url)}>
        <Icon name={icon}/><span><strong>{t('about.' + name)}</strong><span>{t(`about.${name}Hint`)}</span></span></button>)}
    </div>
    <div className="gg-modal-actions"><span className="hint">{t('about.license')}</span><button type="button" className="btn-ghost" onClick={onClose}>{t('common.close')}</button></div>
  </Modal>;
}
