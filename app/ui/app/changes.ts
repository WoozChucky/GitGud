import type { ChangeEntry, ChangeSide } from '../features/changes/ChangesList';
import type { RawEntry, Status } from './types';

/** Porcelain v2 marks an unchanged side with '.'. */
const clean = (flag: string | undefined) => flag === undefined || flag === ' ' || flag === '.' || flag === '?';
const shown = (xy: string) => xy.replace(/\./g, ' ').trimEnd();

export function toEntry(raw: RawEntry): ChangeEntry | null {
  if (raw.Untracked) return { label: '+', path: raw.Untracked.path, kind: 'untracked', xy: '??' };
  if (raw.Modified) return { label: shown(raw.Modified.xy), path: raw.Modified.path, kind: 'modified', xy: raw.Modified.xy };
  if (raw.Renamed) return { label: shown(raw.Renamed.xy), path: raw.Renamed.path, kind: 'renamed', xy: raw.Renamed.xy, origPath: raw.Renamed.orig_path };
  if (raw.Conflicted) return { label: shown(raw.Conflicted.xy), path: raw.Conflicted.path, kind: 'conflicted', xy: raw.Conflicted.xy };
  return null; // ignored files are not changes
}

export const isUnstaged = (entry: ChangeEntry) => entry.kind === 'untracked' || !clean(entry.xy[1]);
export const isStaged = (entry: ChangeEntry) => !clean(entry.xy[0]);

export type Changes = { all: ChangeEntry[]; unstaged: ChangeEntry[]; staged: ChangeEntry[] };

export function splitChanges(status: Status | null): Changes {
  const all = (status?.entries ?? []).map(toEntry).filter(entry => entry !== null);
  return { all, unstaged: all.filter(isUnstaged), staged: all.filter(isStaged) };
}

export const changeCount = (status: Status | null) => status?.entries.filter(entry => !entry.Ignored).length ?? 0;

/** Where a file is after its status changed: the same side if possible, else
 * the other one, else null when it has no changes left. */
export function locate(status: Status, file: { path: string; side: ChangeSide }): { path: string; side: ChangeSide } | null {
  const entry = splitChanges(status).all.find(other => other.path === file.path);
  if (!entry) return null;
  if (file.side === 'staged' ? isStaged(entry) : isUnstaged(entry)) return file;
  const side = file.side === 'staged' ? 'unstaged' : 'staged';
  return (side === 'staged' ? isStaged(entry) : isUnstaged(entry)) ? { ...file, side } : null;
}
