import { Modal } from '../../shared/Modal';
import type { Translate } from '../../shared/shell';
import './dialog.css';

// Only shortcuts that exist in this build.
const SHORTCUTS = [
  ['Ctrl + O', 'open'],
  ['Ctrl + Tab', 'nextTab'],
  ['Ctrl + Shift + PgUp / PgDn', 'moveTab'],
  ['Alt + ← / →', 'history'],
  ['Alt + 1…9', 'favorites'],
  ['Ctrl + F', 'find'],
  ['Ctrl + Alt + F', 'filter'],
  ['↑ / ↓', 'moveRows'],
  ['Space', 'stage'],
  ['Ctrl + Enter', 'commit'],
  ['Ctrl + `', 'terminal'],
  ['← / → / ↑ / ↓', 'splitter'],
  ['Esc', 'escape'],
] as const;

export function ShortcutsOverlay({ t, onClose }: { t: Translate; onClose: () => void }) {
  return <Modal overlayClass="gg-modal-overlay" cardClass="gg-modal-card gg-shortcuts-card" label={t('shortcuts.title')} onEscape={onClose} onBackdrop={onClose}>
    <h3 className="gg-modal-title">{t('shortcuts.title')}</h3>
    <div className="gg-shortcuts">
      {SHORTCUTS.map(([keys, name]) => <div className="gg-shortcut-row" key={name}><kbd>{keys}</kbd><span>{t('shortcuts.' + name)}</span></div>)}
    </div>
    <div className="gg-modal-actions"><button type="button" className="btn-ghost" onClick={onClose}>{t('common.close')}</button></div>
  </Modal>;
}
