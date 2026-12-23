import { createContext, useContext, type ReactNode } from 'react';
import type { TerminalSessions } from '../features/terminal/sessions';
import type { Avatars } from '../features/graph/avatars';
import type { Translate } from '../shared/shell';
import type { App, AppState } from './app';
import { useStore } from './store';
import type { RepoState } from './workspace';

type Services = { app: App; avatars: Avatars; terminals: TerminalSessions };
const Context = createContext<Services | null>(null);

export function AppProvider({ services, children }: { services: Services; children: ReactNode }) {
  return <Context.Provider value={services}>{children}</Context.Provider>;
}

/** Re-renders when the language or date format changes. */
export function useApp(): Services & { t: Translate } {
  const services = useContext(Context);
  if (!services) throw new Error('useApp needs an AppProvider');
  useStore(services.app.store, state => state.ui);
  return { ...services, t: services.app.t };
}

export function useAppState<T>(select: (state: AppState) => T): T {
  return useStore(useContext(Context)!.app.store, select);
}

export function useRepo(path: string): RepoState | undefined {
  return useStore(useContext(Context)!.app.workspace.store, state => state.repos[path]);
}
