import type { RepoDialogTab } from '../../app/app';
import { useApp } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { Modal } from '../../shared/Modal';
import { ClonePanel } from './ClonePanel';
import { RepoFinder } from './RepoFinder';
import './repositories.css';

export function RepoDialog({ tab }: { tab: RepoDialogTab }) {
  const { app, t } = useApp();
  const close = () => app.store.set({ repoDialog: null });
  return <Modal overlayClass="gg-modal-overlay" cardId="repo-dialog" cardClass="gg-modal-card" label={t('repoDialog.open')} onEscape={close} onBackdrop={tab === 'find' ? close : undefined}>
    <header>
      <div className="segment" role="tablist">
        {(['find', 'clone'] as const).map(value => <button key={value} role="tab" aria-selected={tab === value} className={'seg-btn' + (tab === value ? ' active' : '')}
          onClick={() => app.store.set({ repoDialog: value })}>{t('repoDialog.' + value)}</button>)}
      </div>
      <button onClick={() => void app.pickRepo()}><Icon name="folder"/>{t('mgmt.openFolder')}</button>
      <span className="spacer"/>
      <button className="icon-btn" title={t('common.close')} aria-label={t('common.close')} onClick={close}><Icon name="cross"/></button>
    </header>
    {tab === 'clone' ? <ClonePanel/> : <RepoFinder autoFocus/>}
  </Modal>;
}
