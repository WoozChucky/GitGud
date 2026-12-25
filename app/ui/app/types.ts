export type Branch = {
  name: string; oid: string; upstream: string | null; ahead: number; behind: number; is_current: boolean; subject: string;
};
export type RemoteBranch = { name: string; oid: string; remote: string; subject: string };
export type Tag = { name: string; annotated: boolean; oid: string; subject: string; date: string };
/** `index` (`stash@{0}`) is only valid until the next stash operation. */
export type StashEntry = { index: string; oid: string; subject: string };
export type Worktree = { path: string; head_oid: string; branch: string | null; prunable: string | null; is_main: boolean };
export type Submodule = { path: string; oid: string; state: 'in-sync' | 'uninitialized' | 'modified' | 'conflicted'; describe: string | null };
type Named = { branch: string | null; oid: string | null; subject: string | null };
/** A merge, revert, cherry-pick or rebase that waits. Without `oid` it is
 * between two commits. In a rebase, theirs is the own branch. */
export type Stopped = { kind: 'merge' | 'revert' | 'cherry_pick' | 'rebase'; oid: string | null; ours: Named; theirs: Named; message: string };
/** How an abort or a skip went, and the copy that was made before. */
export type EndedOutput = OpOutput & { kept: string | null };
export type BroughtBack = { folder: string; branch: string | null; renamed: Array<{ path: string; to: string }> };
/** What goes when it ends. All of it is copied first, but for `not_kept`. */
export type Losses = {
  files: Array<{ path: string; work: 'solution' | 'changed' | 'staged' | 'deleted' | 'in_the_way' }>;
  commits: Named[];
  not_kept: Array<{ path: string; why: 'too_large' | 'repository' | 'name' }>;
  /** To agree to them. */
  seen: string;
};
export type ConflictFile = {
  xy: string; path: string; worktree: string | null; binary: boolean; has_markers: boolean; has_ours: boolean; has_theirs: boolean;
  /** The versions, which tell this conflict from the next one of the file. */
  stages: { base: string | null; ours: string | null; theirs: string | null };
  /** Why its content is not known now. */
  error?: string | null;
};

export type RawEntry = {
  Untracked?: { path: string };
  Ignored?: { path: string };
  Modified?: { path: string; xy: string };
  Renamed?: { path: string; orig_path: string; xy: string };
  Conflicted?: { path: string; xy: string };
};
export type Status = {
  head_oid: string | null; branch: string | null; upstream: string | null; ahead: number; behind: number; entries: RawEntry[];
};
export type RefKind = 'branch' | 'remote' | 'tag';
export type GraphRef = { name: string; kind: RefKind | string };
export type GraphRow = {
  oid: string; lane: number; parents: string[]; subject: string;
  author_name: string; author_email: string; author_time: number; refs: GraphRef[]; is_head: boolean;
};
/** From a parent up to its child. The line between them runs in `lane`; a
 * `from_oid` without a row is a parent that is not loaded yet. */
export type GraphEdge = { from_oid: string; to_oid: string; from_lane: number; to_lane: number; lane: number };
export type GraphFeed = { head_branch: string | null; head_oid: string | null; rows: GraphRow[]; edges: GraphEdge[] };
export type Remote = { name: string; url: string };
/** `code` is null when the process was killed before exiting. */
export type OpOutput = { code: number | null; stdout: string; stderr: string };

export type UiSettings = {
  terminal_shell: string | null;
  external_editor: string | null;
  confirm: { delete_remote_force: boolean; detached_head_commit: boolean; amend: boolean; default_branch_commit: boolean };
  display: { author_date: 'relative' | 'absolute' | string; graph_avatars: boolean };
  locale: string | null;
  tools: { merge_tool: string | null; diff_tool: string | null };
  editor_profiles: Array<{ name: string; program: string }>;
  /** Minutes between looks at the remotes; 0 = never. */
  sync: { minutes: number };
  /** What the bell tells about. */
  notify: { commits: boolean; pulls: boolean; issues: boolean };
};
