export type Repo = { path: string; name: string };

/** `discovered` is null until the lookup on disk finished. */
export type RepoLibrary = { favorites: string[]; recent: string[]; discovered: Repo[] | null };

export function repoName(path: string): string {
  const parts = path.replace(/[\\/]+$/, '').split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export const toRepo = (path: string): Repo => ({ path, name: repoName(path) });
