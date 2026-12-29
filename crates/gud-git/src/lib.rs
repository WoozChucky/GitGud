//! GitGud git engine: executor + read APIs.
//!
//! Writes always go through the real git binary (hooks/LFS/credential-helper
//! parity); reads are CLI-based, behind the [`GraphSource`](ops::graph::GraphSource)
//! adapter seam so a gitoxide backend can drop in later.

pub mod executor;
pub mod ops;
pub mod resolve;

pub use executor::{
    AskpassConfig, CommandWatcher, EditorConfig, GitError, GitExecutor, GitRun, GitScope,
    SequenceEditorConfig,
};
pub use ops::{
    apply_edits, apply_patch_file, blame_file, branches, checkout, cherry_pick, cherry_pick_abort,
    cherry_pick_continue, cherry_pick_status, commit, commit_file_list, commit_file_sides,
    commit_file_statuses, commit_message, config_get, conflict_files, create_branch, create_tag,
    delete_branch, delete_tag, diff_text, diff_tool_launch, expand_placeholders, fetch, fetch_quietly, graph,
    has_conflict_markers, head_branch, head_commit_oid, image_sides, is_image_path, log, looks_like_program,
    merge_commit, merge_tool_launch, parse_blame_porcelain, parse_cmd_template, parse_file_diff,
    parse_porcelain_v2, parse_todo, patch_for_hunk, pull, push, push_head_to, push_tags, rebase_abort,
    rebase_continue, rebase_plain, rebase_start, rebase_status, reflog, remote_branches, remotes,
    rename_branch, reset_to, resolve_conflict, revert_commit, serialize_todo, set_upstream, stage,
    stage_hunk, stash_apply, stash_drop, stash_list, stash_pop, stash_push, status, stopped,
    submodule_update, submodules, tags, to_merge, unstage, unstage_hunk, working_file_sides, worktree_add,
    worktree_list, worktree_prune, worktree_remove, BlameLine, BranchInfo, BroughtBack, CherryPickStatus,
    CliGraphSource, CommitFileSides, CommitFileStatus, CommitOptions, ConflictFile, DiffMode, DiffTarget,
    Ended, FeedData, FileDiff, GraphEdge, GraphFeed, GraphRow, GraphSource, HeadState, How, Hunk, ImageFrom,
    ImageSides, Kept, LaunchPlan, Losses, LostFile, MergeText, Named, NotAsText, RawRef, ReadFrom,
    RebaseStatus, RefInfo, ReflogEntry, RemoteBranchInfo, RemoteInfo, ResolveStrategy, StashEntry,
    StatusEntry, StatusReport, Stopped, StoppedKind, SubmoduleInfo, SubmoduleState, TagInfo, ToMerge,
    TodoAction, TodoLine, ToolKind, Work, WorktreeInfo,
};
pub use resolve::{git_candidates, resolve_git_bin, resolve_git_bin_with, GIT_BIN_ENV};
