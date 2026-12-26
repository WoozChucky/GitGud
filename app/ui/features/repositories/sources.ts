import { uiState } from '../../app/ui-state';

/** Hosts an account can be connected to, as the backend's commands name them. */
export const HOST_NAMES = { github: 'GitHub', gitlab: 'GitLab', bitbucket: 'Bitbucket', azure: 'Azure DevOps', codeberg: 'Codeberg' } as const;
export type HostId = keyof typeof HOST_NAMES;
export type CloneSource = 'url' | HostId;

const KEY = 'gg.clone.source';

/** Where the clone dialog looks: the place used last. */
export function cloneSource(): CloneSource {
  const saved = uiState.get(KEY);
  return typeof saved === 'string' && Object.hasOwn(HOST_NAMES, saved) ? saved as HostId : 'url';
}
export const setCloneSource = (source: CloneSource): void => uiState.set(KEY, source);
