//! Rebase operations + interactive-rebase todo handling (Phase 3).
//!
//! The todo format is git's sequencer todo list: `<command> <rest>`
//! lines (pick/reword/edit/squash/fixup/drop carry `<sha> <subject>`,
//! exec/label/break/merge carry their own syntax) plus `#` comment lines.
//! The parser is deliberately lenient: anything it doesn't understand
//! round-trips verbatim (`editable: false`). `drop` is accepted by git
//! even though the docs barely mention it (verified empirically).
//!
//! `rebase_start` runs `git rebase -i <base>` and returns the run as-is:
//! a rebase that stops on a conflict exits non-zero and stays in progress
//! — that's a state the UI shows, not an error. The todo editor is
//! whatever the executor is wired with: the app uses `gud-seqeditor`,
//! tests use small batch scripts / sed.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::ending::{self, Ended};
use crate::ops::stopped::{self, StoppedKind};

// ---- todo list ----

/// Todo line commands the UI may change. Git accepts the full word and
/// the one-letter abbreviation; the parser normalizes to these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TodoAction {
    Pick,
    Reword,
    Edit,
    Squash,
    Fixup,
    Drop,
    /// exec/label/break/merge/comment/blank/unrecognized — never edited,
    /// the raw line is preserved verbatim.
    Other,
}

impl TodoAction {
    fn from_word(word: &str) -> Option<TodoAction> {
        Some(match word.to_ascii_lowercase().as_str() {
            "pick" | "p" => TodoAction::Pick,
            "reword" | "r" => TodoAction::Reword,
            "edit" | "e" => TodoAction::Edit,
            "squash" | "s" => TodoAction::Squash,
            "fixup" | "f" => TodoAction::Fixup,
            "drop" | "d" => TodoAction::Drop,
            _ => return None,
        })
    }

    fn word(self) -> &'static str {
        match self {
            TodoAction::Pick => "pick",
            TodoAction::Reword => "reword",
            TodoAction::Edit => "edit",
            TodoAction::Squash => "squash",
            TodoAction::Fixup => "fixup",
            TodoAction::Drop => "drop",
            TodoAction::Other => "pick", // unreachable: Other lines keep their raw form
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TodoLine {
    pub action: TodoAction,
    /// Short oid (editable actions only).
    pub commit: Option<String>,
    pub subject: String,
    /// True when the UI may change `action` (pick..drop).
    pub editable: bool,
    /// Original line — source of truth for `Other` lines and for
    /// preserving exact formatting of untouched lines.
    pub raw: String,
}

/// Parse a git rebase todo. Lines git didn't produce in a shape we know
/// (comments, exec, label, merge, blanks, anything unrecognized) come
/// back as `TodoAction::Other` with the raw line intact.
pub fn parse_todo(content: &str) -> Vec<TodoLine> {
    content
        .lines()
        .map(|line| {
            let raw = line.trim_end_matches('\r');
            let body = raw.trim_start();
            let other = || TodoLine {
                action: TodoAction::Other,
                commit: None,
                subject: String::new(),
                editable: false,
                raw: raw.to_string(),
            };
            if body.is_empty() || body.starts_with('#') {
                return other();
            }
            let mut it = body.splitn(3, char::is_whitespace);
            let command = it.next().unwrap_or("");
            let Some(action) = TodoAction::from_word(command) else {
                return other();
            };
            let commit = it.next().map(str::to_string);
            let subject = it.next().unwrap_or("").to_string();
            TodoLine { action, commit, subject, editable: true, raw: raw.to_string() }
        })
        .collect()
}

/// Rebuild a todo file from parsed lines (each line's `raw` form).
pub fn serialize_todo(lines: &[TodoLine]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(&line.raw);
        out.push('\n');
    }
    out
}

/// Apply UI edits to a parsed todo.
///
/// `order[i]` is the original line index for output position `i` — a
/// permutation of `0..lines.len()` (reordering; the Phase 1 UI never
/// drops lines, `drop` is an action change). `actions[i]` replaces the
/// command word for editable lines when non-empty ("" = keep); unknown
/// words are an error. Non-editable lines pass through verbatim.
pub fn apply_edits(lines: &[TodoLine], order: &[usize], actions: &[String]) -> Result<String, String> {
    if order.len() != actions.len() {
        return Err(format!("order/actions length mismatch: {} vs {}", order.len(), actions.len()));
    }
    if order.len() != lines.len() {
        return Err(format!("expected {} edits, got {}", lines.len(), order.len()));
    }
    let mut seen = vec![false; lines.len()];
    for &i in order {
        let Some(slot) = seen.get_mut(i) else {
            return Err(format!("line index {i} out of range"));
        };
        if *slot {
            return Err(format!("duplicate line index {i}"));
        }
        *slot = true;
    }
    let mut out = String::new();
    for (pos, &idx) in order.iter().enumerate() {
        let src = &lines[idx];
        let word = actions[pos].trim();
        let raw = if src.editable && !word.is_empty() {
            let Some(action) = TodoAction::from_word(word) else {
                return Err(format!("unknown todo action: {word}"));
            };
            if action == src.action {
                src.raw.clone()
            } else {
                let line = match &src.commit {
                    Some(oid) => format!("{} {oid} {}", action.word(), src.subject),
                    None => format!("{} {}", action.word(), src.subject),
                };
                line.trim_end().to_string()
            }
        } else {
            src.raw.clone()
        };
        out.push_str(&raw);
        out.push('\n');
    }
    Ok(out)
}

// ---- rebase operations ----

/// Whether a rebase is in progress and which backend runs it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RebaseStatus {
    pub in_progress: bool,
    /// `merge` (interactive/merge backend: `.git/rebase-merge`) or `apply`
    /// (am/patch backend: `.git/rebase-apply`); `None` when idle.
    pub backend: Option<String>,
    /// Rebase target (`onto` file), when present.
    pub onto: Option<String>,
    /// Branch being rebased (`head-name` file), when present.
    pub head_name: Option<String>,
}

fn read_trimmed(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Rebase state from `.git/rebase-merge|rebase-apply` (the git dir is
/// resolved through `git rev-parse --absolute-git-dir`, so linked
/// worktrees work too).
pub async fn rebase_status(exec: &GitExecutor, repo: &Path) -> Result<RebaseStatus, GitError> {
    let git_dir = stopped::git_dir(exec, repo).await?;
    for (dir_name, backend) in [("rebase-merge", "merge"), ("rebase-apply", "apply")] {
        let dir = git_dir.join(dir_name);
        if dir.is_dir() {
            return Ok(RebaseStatus {
                in_progress: true,
                backend: Some(backend.to_string()),
                onto: read_trimmed(dir.join("onto")),
                head_name: read_trimmed(dir.join("head-name")),
            });
        }
    }
    Ok(RebaseStatus { in_progress: false, backend: None, onto: None, head_name: None })
}

/// `git rebase -i <base>`. The todo editor is the executor's wiring
/// (`gud-seqeditor` in the app). A non-zero exit is not an error here: a
/// rebase that stops on a conflict exits non-zero and stays in progress —
/// the caller inspects [`rebase_status`]. When the editor itself fails,
/// git aborts cleanly (verified: no rebase state, branch untouched).
pub async fn rebase_start(exec: &GitExecutor, repo: &Path, base: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["rebase", "-i", base]).await
}

/// `git rebase <base>` — the plain (non-interactive) rebase behind the
/// branch-drag menu's "Rebase X onto Y". Same contract as [`rebase_start`]:
/// a conflict stop exits non-zero and stays in progress for
/// [`rebase_status`]/the rebase hub.
pub async fn rebase_plain(exec: &GitExecutor, repo: &Path, base: &str) -> Result<GitRun, GitError> {
    exec.run(repo, &["rebase", base]).await
}

/// Continue after resolving a conflict (stage + commit the resolution
/// first). Runs to completion; a further conflict stop exits non-zero
/// and stays in progress.
pub async fn rebase_continue(exec: &GitExecutor, repo: &Path) -> Result<GitRun, GitError> {
    exec.run(repo, &["rebase", "--continue"]).await
}

/// Abort: restores the original branch and clears rebase state. New files that
/// were staged meanwhile stay, and there is a copy of all that goes, see
/// [`ending`].
pub async fn rebase_abort(exec: &GitExecutor, repo: &Path) -> Result<Ended, GitError> {
    ending::abort_unasked(exec, repo, StoppedKind::Rebase).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic todo: git's comment block, two picks, an exec and a
    /// label line (merge-backend shapes), CRLF line endings.
    const SAMPLE: &str = "# This is a INTERACTIVE rebase.\n\
# Lines start with the action to perform.\n\
#\n\
# pick <commit>   = use commit\n\
# s, squash <commit> = use commit, but meld into previous commit\n\
\r\n\
pick 1111111 first commit\r\n\
p 2222222 second commit\r\n\
exec make test\r\n\
label checkpoint\r\n\
squash 3333333 third commit\r\n";

    #[test]
    fn parse_classifies_and_preserves_raw() {
        let lines = parse_todo(SAMPLE);
        // 5 comment lines + blank + 5 action lines.
        assert_eq!(lines.len(), 11);
        assert!(lines[..5].iter().all(|l| l.action == TodoAction::Other && !l.editable));
        assert_eq!(lines[5].action, TodoAction::Other); // blank

        let pick = &lines[6];
        assert_eq!(pick.action, TodoAction::Pick);
        assert_eq!(pick.commit.as_deref(), Some("1111111"));
        assert_eq!(pick.subject, "first commit");
        assert!(pick.editable);
        assert_eq!(pick.raw, "pick 1111111 first commit");

        // One-letter abbreviation normalizes to the full action.
        assert_eq!(lines[7].action, TodoAction::Pick);
        assert_eq!(lines[7].commit.as_deref(), Some("2222222"));

        // exec/label/squash: exec and label are Other; squash is editable.
        assert_eq!(lines[8].action, TodoAction::Other);
        assert_eq!(lines[9].action, TodoAction::Other);
        assert_eq!(lines[10].action, TodoAction::Squash);
        assert!(lines[10].editable);
    }

    #[test]
    fn parse_roundtrips_verbatim() {
        let lines = parse_todo(SAMPLE);
        let serialized = serialize_todo(&lines);
        // serialize emits LF (git's own form); the CRLF sample normalizes.
        let expected = SAMPLE.replace("\r\n", "\n");
        assert_eq!(serialized, expected);
        // Re-parsing the output yields the same lines.
        assert_eq!(parse_todo(&serialized), lines);
    }

    #[test]
    fn apply_edits_reorders_and_reacts() {
        let lines = parse_todo("pick 1111111 one\npick 2222222 two\n# comment\n");
        // Swap the two picks, change the second to squash, keep comment.
        let out = apply_edits(&lines, &[1, 0, 2], &["squash".to_string(), "pick".to_string(), String::new()])
            .unwrap();
        assert_eq!(out, "squash 2222222 two\npick 1111111 one\n# comment\n");
    }

    #[test]
    fn apply_edits_keeps_abbreviation_raw_when_action_unchanged() {
        // `p` stays `p` when the UI sends back the normalized word.
        let lines = parse_todo("p 1111111 one\n");
        let out = apply_edits(&lines, &[0], &["pick".to_string()]).unwrap();
        assert_eq!(out, "p 1111111 one\n");
    }

    #[test]
    fn apply_edits_validates() {
        let lines = parse_todo("pick 1111111 one\npick 2222222 two\n");
        assert!(apply_edits(&lines, &[0, 0], &["".into(), "".into()]).is_err()); // duplicate
        assert!(apply_edits(&lines, &[0, 5], &["".into(), "".into()]).is_err()); // out of range
        assert!(apply_edits(&lines, &[0, 1], &["".into()]).is_err()); // length mismatch
        assert!(apply_edits(&lines, &[0, 1], &["nope".into(), "".into()]).is_err()); // unknown action
                                                                                     // Non-editable lines ignore action overrides (verbatim passthrough).
        let lines = parse_todo("exec make test\n");
        let out = apply_edits(&lines, &[0], &["drop".to_string()]).unwrap();
        assert_eq!(out, "exec make test\n");
    }
}
