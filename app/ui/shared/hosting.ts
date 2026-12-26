import type { Provider } from './providers';

export type UserRef = { login: string; avatar_url: string | null };
/** A repository at its host and the account it is seen with. It comes from the
 * backend, stays with what was loaded with it, and goes back with every command
 * about that. The backend refuses when this is no longer the account in use. */
export type Host = {
  profile: string; provider: Provider; server: string | null; repo: { owner: string; name: string };
  /** Tells one login from another; not a secret. */
  login: string;
};
export type Label = { name: string; color: string };
export type Comment = {
  /** Tells it from the others of the same discussion; empty when the service did not say. */
  id: string;
  author: UserRef; body: string; created_at: string;
};
/** Oldest first. `has_more` when older ones are left out. */
export type Discussion = { comments: Comment[]; has_more: boolean };
export type PullRequest = {
  number: number; title: string; state: 'open' | 'merged' | 'closed'; author: UserRef;
  source_branch: string; target_branch: string; draft: boolean;
  created_at: string; updated_at: string; url: string; labels: Label[];
  /** Markdown. */
  body: string;
  /** The newest commit of the source branch, where the host tells. */
  head_commit: string | null;
};
/** Whether it has other commits by now than when `seen` was its newest. A host may shorten them. */
export const isAhead = ({ head_commit }: PullRequest, seen: string | null) =>
  !!head_commit && !!seen && !head_commit.startsWith(seen) && !seen.startsWith(head_commit);
/** One to show. `host` is where it was read from: `origin` need not be that any more. */
export type PullJump = { repoPath: string; host: Host; pr: PullRequest };
export type Issue = {
  number: number; title: string; state: 'open' | 'closed'; author: UserRef; assignees: UserRef[];
  /** The host's own state and type names, e.g. "Active" and "Bug" on Azure DevOps. */
  status: string | null; kind: string | null;
  created_at: string; updated_at: string; url: string; labels: Label[];
  /** Markdown. */
  body: string;
};

export const STATE_KEYS = {
  open: 'tabs.pulls.stateOpen',
  merged: 'tabs.pulls.stateMerged',
  closed: 'tabs.pulls.stateClosed',
} as const;
export type PullState = keyof typeof STATE_KEYS;
