import { useApp, useAppState } from '../../app/context';
import { useStore } from '../../app/store';
import { Modal } from '../../shared/Modal';
import './native-offer.css';

/** Offers the native interface to those who never chose, in the corner and
 * without taking the keyboard. A new version comes first: it may well be about
 * that interface. */
export function NativeOffer() {
  const { app, t } = useApp();
  const { card, error, changing } = useStore(app.interfaces.store, state => state);
  const update = useAppState(state => state.update);
  const shows = card === 'asked' || card === 'offered' && !update;
  // It is there before its content, or nobody would be told of that.
  return <>
    <div id="native-offer" role="status">{shows && <section className="native-card" aria-label={t('interface.offerTitle')}>
      <header><strong>{t('interface.offerTitle')}</strong><span className="native-preview">{t('interface.preview')}</span></header>
      <p>{t('interface.offerText')}</p>
      <p>{t('interface.offerBack')}</p>
      {error && <p className="native-error" role="alert">{error}</p>}
      <div className="native-actions">
        <button onClick={app.interfaces.decline}>{t('interface.decline')}</button>
        <button className="btn-primary" onClick={() => void app.interfaces.change('native')}>{t('interface.try')}</button>
      </div>
    </section>}</div>
    {changing && <Modal overlayClass="gg-modal-overlay" cardClass="gg-modal-card" label={t('interface.opening')}><p className="gg-modal-msg">{t('interface.opening')}</p></Modal>}
  </>;
}
