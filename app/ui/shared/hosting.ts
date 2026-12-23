export type UserRef = { login: string; avatar_url: string | null };
export type Label = { name: string; color: string };
export type Comment = { id: number | string; author: UserRef; body: string; created_at: string };
export type PullRequest = {
  number: number; title: string; state: 'open' | 'merged' | 'closed'; author: UserRef;
  source_branch: string; target_branch: string; draft: boolean;
  created_at: string; updated_at: string; url: string; labels: Label[];
  /** Markdown. */
  body: string;
};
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
