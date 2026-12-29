//! Read/write git operations. Writes go through the real git binary
//! (hooks/LFS/credential-helper parity); large-feed reads move to gix in
//! later phases.

pub mod blame;
pub mod branch;
pub mod cherry;
pub mod clone;
pub mod conflicts;
pub mod diff;
pub mod discard;
pub mod ending;
pub mod graph;
pub mod history;
pub mod kept;
pub mod lists;
pub mod log;
pub mod overview;
pub mod rebase;
pub mod reflog;
pub mod solved;
pub mod staging;
pub mod stash;
pub mod status;
pub mod stopped;
pub mod submodule;
pub mod tag;
pub mod to_merge;
pub mod tools;
pub mod worktree;

pub use blame::{blame_file, parse_blame_porcelain, BlameLine};
pub use branch::{
    add_remote, branches, checkout, commits_only_on, create_branch, delete_branch, delete_remote_branch,
    fetch, fetch_quietly, pull, push, push_head_to, remote_branches, remotes, remove_remote, rename_branch,
    set_remote_url, set_upstream, BranchInfo, RemoteBranchInfo, RemoteInfo,
};
pub use cherry::{
    cherry_pick, cherry_pick_abort, cherry_pick_continue, cherry_pick_status, CherryPickStatus,
};
pub use clone::{clone, CloneProgress};
pub use conflicts::{
    conflict_files, has_conflict_markers, resolve_conflict, resolve_this_conflict, ConflictFile,
    ResolveStrategy, Stages,
};
pub use diff::{
    commit_details, commit_file_list, commit_file_sides, commit_file_statuses, commit_message, diff_text,
    image_sides, is_image_path, parse_file_diff, patch_for_hunk, working_file_sides, CommitDetails,
    CommitFileSides, CommitFileStatus, DiffTarget, FileDiff, Hunk, ImageFrom, ImageSides, MAX_IMAGE_BYTES,
};
pub use discard::discard;
pub use ending::{Ended, How, Losses, LostFile, NotKept, Why, Work};
pub use graph::{
    graph, head_branch, head_commit_oid, CliGraphSource, FeedData, GraphEdge, GraphFeed, GraphRow,
    GraphSource, HeadState, RawRef, RefInfo,
};
pub use history::{merge_commit, reset_to, revert_commit};
pub use kept::{BroughtBack, Kept, Renamed};
pub use lists::{lists, RepoLists};
pub use log::{log, LogEntry};
pub use overview::{files, overview, Overview, RepoFiles};
pub use rebase::{
    apply_edits, parse_todo, rebase_abort, rebase_continue, rebase_plain, rebase_start, rebase_status,
    serialize_todo, RebaseStatus, TodoAction, TodoLine,
};
pub use reflog::{reflog, ReflogEntry};
pub use solved::{mark_solved, solved_files, undo_solved, Marked, Reason, SolvedFile, Undone};
pub use staging::{apply_patch_file, commit, stage, stage_hunk, unstage, unstage_hunk, CommitOptions};
pub use stash::{stash_apply, stash_drop, stash_list, stash_pop, stash_push, StashEntry};
pub use status::{parse_porcelain_v2, status, StatusEntry, StatusReport};
pub use stopped::{stopped, Named, Stopped, StoppedKind};
pub use submodule::{submodule_update, submodules, SubmoduleInfo, SubmoduleState};
pub use tag::{create_tag, delete_tag, push_tags, tags, TagInfo};
pub use to_merge::{to_merge, MergeText, NotAsText, ReadFrom, ToMerge};
pub use tools::{
    config_get, diff_tool_launch, expand_placeholders, looks_like_program, merge_tool_launch,
    parse_cmd_template, DiffMode, LaunchPlan, ToolKind,
};
pub use worktree::{worktree_add, worktree_list, worktree_prune, worktree_remove, WorktreeInfo};
