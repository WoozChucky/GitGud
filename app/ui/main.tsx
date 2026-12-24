import './styles/tokens.css';
import './styles/base.css';
import { createRoot } from 'react-dom/client';
import { App } from './app/app';
import { tauriBackend } from './app/backend';
import { AppProvider } from './app/context';
import { Shell } from './app/Shell';
import { uiState } from './app/ui-state';
import { Avatars } from './features/graph/avatars';
import { TerminalSessions } from './features/terminal/sessions';
import { Guard } from './shared/Guard';
import { watchProblems } from './shared/problems';

const backend = tauriBackend();
watchProblems(text => void backend.invoke('note_problem', { text }).catch(() => {}));

// The webview's own menu offers only browser actions; fields keep theirs.
window.addEventListener('contextmenu', event => {
  if (!(event.target instanceof Element && event.target.closest('input, textarea, pre, .monaco-editor'))) event.preventDefault();
});

const splash = document.getElementById('splash');
// A backend that never answers must not leave the window covered.
const uncover = () => splash?.remove();
setTimeout(uncover, 10_000);

// Sizes, folds and drafts are read while drawing, so they come first.
void uiState.load(backend).then(() => {
  const app = new App(backend);
  const services = { app, avatars: new Avatars(backend.invoke), terminals: new TerminalSessions(backend, () => app.t) };
  window.addEventListener('unhandledrejection', event => app.fail(event.reason));
  createRoot(document.getElementById('root')!).render(<AppProvider services={services}><Guard t={app.t} onReload={() => location.reload()}><Shell/></Guard></AppProvider>);
  void app.start().finally(uncover);
  app.watchForUpdates();
});
