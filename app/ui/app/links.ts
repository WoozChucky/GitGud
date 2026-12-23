import type { Remote } from './types';

/** `origin/feat/x` → origin + feat/x; a local name has no remote half. */
export function splitRemoteRef(name: string): { remote: string | null; branch: string } {
  const slash = name.indexOf('/');
  return slash > 0 ? { remote: name.slice(0, slash), branch: name.slice(slash + 1) } : { remote: null, branch: name };
}

/** Repository home page for a git URL: scp-style and ssh URLs become https. */
export function webRoot(url: string): string | null {
  const clean = url.trim().replace(/\/+$/, '').replace(/\.git$/, '');
  const ssh = /^(?:ssh:\/\/)?(?:[\w.-]+@)([^:/]+)(?::(?:\d+\/)?|\/)(.+)$/.exec(clean);
  if (ssh && !/^https?:/i.test(clean)) return `https://${ssh[1]}/${ssh[2]}`;
  if (!/^https?:\/\//i.test(clean)) return null;
  // Never copy or open embedded credentials.
  return clean.replace(/^(https?:\/\/)[^/@]*@/i, '$1');
}

function hostOf(root: string): string {
  try { return new URL(root).hostname; } catch { return ''; }
}

/** Slashes in branch names stay readable; everything else is escaped. */
const branchPath = (branch: string) => branch.split('/').map(encodeURIComponent).join('/');

export function commitUrl(remote: Remote, oid: string): string | null {
  const root = webRoot(remote.url);
  if (!root) return null;
  const host = hostOf(root);
  if (host === 'gitlab.com') return `${root}/-/commit/${oid}`;
  if (host === 'bitbucket.org') return `${root}/commits/${oid}`;
  return `${root}/commit/${oid}`;
}

/** Hosts we do not recognise get their repository home page. */
export function branchUrl(remote: Remote, branch: string): string | null {
  const root = webRoot(remote.url);
  if (!root) return null;
  const host = hostOf(root);
  if (host === 'github.com') return `${root}/tree/${branchPath(branch)}`;
  if (host === 'gitlab.com') return `${root}/-/tree/${branchPath(branch)}`;
  if (host === 'bitbucket.org') return `${root}/branch/${branchPath(branch)}`;
  return root;
}

/** Page that opens a pull or merge request from `head` into `base`. Without a
 * base the host picks its default branch. */
export function pullRequestUrl(remote: Remote, base: string | null, head: string): string | null {
  const root = webRoot(remote.url);
  if (!root) return null;
  const host = hostOf(root);
  const into = base === null ? null : encodeURIComponent(base), from = encodeURIComponent(head);
  if (host === 'github.com') return `${root}/compare/${into === null ? '' : into + '...'}${from}?expand=1`;
  if (host === 'gitlab.com') {
    return `${root}/-/merge_requests/new?merge_request%5Bsource_branch%5D=${from}` + (into === null ? '' : `&merge_request%5Btarget_branch%5D=${into}`);
  }
  if (host === 'bitbucket.org') return `${root}/pull-requests/new?source=${from}` + (into === null ? '' : `&dest=${into}`);
  return root;
}

/** Where an Azure DevOps organization, given by name or address, makes tokens;
 * the page that explains them while none is given. */
export function azureTokens(organization: string): string {
  const [, name] = /^(?:https?:\/\/)?(?:[^@/]*@)?(?:dev\.azure\.com\/)?([\w-]+)(?:\.visualstudio\.com)?(?:\/|$)/i.exec(organization.trim()) ?? [];
  return name ? `https://dev.azure.com/${name}/_usersSettings/tokens` : 'https://learn.microsoft.com/en-us/azure/devops/organizations/accounts/use-personal-access-tokens-to-authenticate';
}

/** GitGud's own pages. */
export const PROJECT = 'https://github.com/WoozChucky/GitGud';
export const WEBSITE = 'https://woozchucky.github.io/GitGud/';
export const FEATURE_REQUEST = `${PROJECT}/issues/new?template=feature_request.yml`;

/** Longer addresses are refused by GitHub. */
const ADDRESS = 7000;

/** The bug form, with the fields filled in that GitGud knows the answer to.
 * Of the noted problems, the latest that fit. */
export function bugReport(about: { version: string; system: string } | null, problems = ''): string {
  const known: Record<string, string> = about ? { version: about.version, system: about.system } : {};
  const lines = problems.trim().split('\n');
  while (encodeURIComponent(lines.join('\n')).length > ADDRESS) lines.shift();
  if (lines.join('')) known.output = lines.join('\n');
  return `${PROJECT}/issues/new?` + new URLSearchParams({ template: 'bug_report.yml', ...known });
}
