export type Provider = 'github' | 'gitlab' | 'bitbucket' | 'azure-devops' | 'codeberg';

type ProviderInfo = {
  name: string;
  connectTitle: string; needToken: string; connect: string; openOn: string; mergeTitle: string; confirmMerge: string;
  /** GitLab applies the project's merge method; its API has no per-request rebase. */
  canRebase: boolean;
  /** Per-user review events. */
  hasReviews: boolean;
  hasStacks: boolean;
  /** Bitbucket shut its issue tracker down. */
  hasIssues: boolean;
};

const info = (name: string, suffix: string, needToken: string, connect: string, openOn: string, extra: Pick<ProviderInfo, 'canRebase' | 'hasReviews' | 'hasStacks'> & { hasIssues?: boolean }): ProviderInfo => ({
  name,
  hasIssues: true,
  connectTitle: 'tabs.pulls.emptyNeedToken' + (suffix || 'Github'),
  needToken: 'tabs.pulls.' + needToken,
  connect: 'tabs.pulls.' + connect,
  openOn: 'tabs.pulls.' + openOn,
  mergeTitle: 'tabs.pulls.mergeTitle' + suffix,
  confirmMerge: 'tabs.pulls.confirmMerge' + suffix,
  ...extra,
});

export const PROVIDERS: Record<Provider, ProviderInfo> = {
  github: info('GitHub', '', 'needToken', 'connect', 'openOnGitHub', { canRebase: true, hasReviews: true, hasStacks: true }),
  gitlab: info('GitLab', 'Gitlab', 'needTokenGitlab', 'connectGitLab', 'openOnGitLab', { canRebase: false, hasReviews: false, hasStacks: false }),
  bitbucket: info('Bitbucket', 'Bitbucket', 'needTokenBitbucket', 'connectBitbucket', 'openOnBitbucket', { canRebase: true, hasReviews: false, hasStacks: false, hasIssues: false }),
  'azure-devops': info('Azure DevOps', 'Azure', 'needTokenAzure', 'connectAzure', 'openOnAzure', { canRebase: true, hasReviews: false, hasStacks: false }),
  codeberg: info('Codeberg', 'Codeberg', 'needTokenCodeberg', 'connectCodeberg', 'openOnCodeberg', { canRebase: true, hasReviews: true, hasStacks: false }),
};
