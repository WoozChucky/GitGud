import { useApp } from '../../app/context';
import { Icon } from '../../shared/Icon';
import { RepoFinder } from './RepoFinder';
import './repositories.css';

/** Start page: pick up where you left, or bring in something new. */
export function Welcome() {
  const { app, t } = useApp();
  return <main id="welcome">
    <header><h1>{t('welcome.heading')}</h1><span className="spacer"/>
      <button onClick={() => void app.pickRepo()}><Icon name="folder"/>{t('mgmt.openFolder')}</button>
      <button className="btn-primary" onClick={() => app.store.set({ repoDialog: 'clone' })}><Icon name="pull"/>{t('repoDialog.cloneButton')}</button>
    </header>
    <RepoFinder/>
  </main>;
}
