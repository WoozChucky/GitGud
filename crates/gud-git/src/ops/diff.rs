//! Diff text for the diff pane, plus structured hunk parsing for
//! hunk-level staging (Phase 6 part 6a).

use std::path::Path;

use crate::executor::{GitError, GitExecutor};

/// What the first commit is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Undo what the user's configuration may change about a diff: these are
/// parsed, and applied again to stage a hunk.
const PLAIN: [&str; 5] = ["--no-color", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/", "-U3"];

/// What to diff.
pub enum DiffTarget<'a> {
    /// Worktree vs index (`git diff`).
    Unstaged,
    /// Index vs HEAD (`git diff --cached`).
    Staged,
    /// What the last commit becomes when amended: index vs HEAD's parent.
    Amended,
    /// One commit's patch (`git show`).
    Commit(&'a str),
    /// A branch's changes against its base (`git diff base...head`, the
    /// merge-base form a pull request's "Files changed" uses).
    Range(&'a str, &'a str),
}

/// Diff text for `target`, optionally limited to one path.
pub async fn diff_text(
    exec: &GitExecutor,
    repo: &Path,
    target: DiffTarget<'_>,
    path: Option<&str>,
) -> Result<String, GitError> {
    let range_spec; // outlives the match arm's borrow (E0716)
    let what: &[&str] = match target {
        DiffTarget::Amended => {
            let parent = exec.run(repo, &["rev-parse", "--verify", "--quiet", "HEAD^"]).await?;
            &["diff", "--cached", if parent.code == Some(0) { "HEAD^" } else { EMPTY_TREE }]
        }
        DiffTarget::Unstaged => &["diff"],
        DiffTarget::Staged => &["diff", "--cached"],
        DiffTarget::Commit(oid) => &["show", "--pretty=fuller", oid],
        DiffTarget::Range(base, head) => {
            range_spec = format!("{base}...{head}");
            &["diff", &range_spec]
        }
    };
    let mut args = what.to_vec();
    args.extend(PLAIN);
    if let Some(p) = path {
        args.insert(0, "--literal-pathspecs"); // `[id].tsx` is a name, not a pattern
        args.push("--");
        args.push(p);
    }
    let run = exec.run_ok(repo, &args).await?;
    Ok(run.stdout)
}

/// Preview a single untracked file against the empty tree without modifying
/// the index. Only paths reported as untracked by this repository are allowed.
pub async fn untracked_diff_text(exec: &GitExecutor, repo: &Path, path: &str) -> Result<String, GitError> {
    use std::path::Component;
    if path.is_empty() || !Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(GitError::InvalidArg("invalid untracked path".into()));
    }
    let status = super::status::status(exec, repo).await?;
    if !status
        .entries
        .iter()
        .any(|e| matches!(e, super::status::StatusEntry::Untracked { path: p } if p == path))
    {
        return Err(GitError::InvalidArg("file is no longer untracked".into()));
    }
    if std::fs::symlink_metadata(repo.join(path)).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(GitError::InvalidArg("untracked directory: stage the entire directory".into()));
    }
    // `--no-index` returns 1 for a difference. Lossy output is display-only;
    // untracked files are staged whole, never by applying this preview patch.
    let mut args = vec!["diff", "--no-index"];
    args.extend(PLAIN);
    args.extend(["--", "/dev/null", path]);
    let run = exec.run_lossy(repo, &args).await?;
    if run.code == Some(0) || run.code == Some(1) {
        Ok(run.stdout)
    } else {
        Err(GitError::Failed { code: run.code, stderr: run.stderr })
    }
}

/// One diff hunk: the `@@ … @@` header line plus its body lines
/// (context/added/removed, verbatim — leading byte kept, `\r` included
/// when the file uses CRLF).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<String>,
}

/// A parsed unified diff for one file: everything before the first hunk
/// (the `diff --git` / `index` / `---` / `+++` / mode lines), the hunks,
/// and the binary flag (binary diffs carry no hunks — probe-verified).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileDiff {
    pub header_lines: Vec<String>,
    pub hunks: Vec<Hunk>,
    pub binary: bool,
}

/// Split unified-diff text into header + hunks. A line starting exactly
/// with `@@` opens a hunk: body lines always start with ' ', '+', '-' or
/// the `\ No newline` marker, so the prefix is unambiguous (verified
/// against real `git diff` output).
pub fn parse_file_diff(text: &str) -> FileDiff {
    let mut header_lines = Vec::new();
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut binary = false;
    for line in text.split('\n') {
        if line.starts_with("@@") {
            // Body lines accumulate via `hunks.last_mut()` below.
            hunks.push(Hunk { header: line.to_string(), lines: Vec::new() });
            continue;
        }
        if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            binary = true;
        }
        if let Some(last) = hunks.last_mut() {
            last.lines.push(line.to_string());
        } else {
            header_lines.push(line.to_string());
        }
    }
    // `git diff` output ends with a trailing newline -> split yields one
    // empty final line; drop exactly that so hunks stay byte-exact.
    if text.ends_with('\n') {
        if let Some(last) = hunks.last_mut() {
            last.lines.pop();
        } else if header_lines.last().map(String::as_str) == Some("") {
            header_lines.pop();
        }
    }
    FileDiff { header_lines, hunks, binary }
}

/// Reconstruct an applyable patch: file header + one hunk, joined with
/// `\n` and a trailing `\n` (byte-exact; `git apply` rejects CRLF-mangled
/// patches). `None` when the index is out of range or the
/// diff has no hunks (binary / header-only).
pub fn patch_for_hunk(diff: &FileDiff, index: usize) -> Option<String> {
    let hunk = diff.hunks.get(index)?;
    let mut out = String::new();
    for line in &diff.header_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&hunk.header);
    out.push('\n');
    for line in &hunk.lines {
        out.push_str(line);
        out.push('\n');
    }
    Some(out)
}

/// Files a commit touched (Phase 6 part 6b).
///
/// `git -c core.quotepath=false show --name-only --format= --first-parent
/// <oid>` handles all three shapes uniformly — root commit (vs empty
/// tree), normal commit, and merge = diff vs the first parent (what the
/// merge brought in). Plain `diff-tree --name-only` is empty for both
/// merges and roots (probe-verified).
pub async fn commit_file_list(exec: &GitExecutor, repo: &Path, oid: &str) -> Result<Vec<String>, GitError> {
    let run = exec
        .run_ok(
            repo,
            &["-c", "core.quotepath=false", "show", "--name-only", "--format=", "--first-parent", oid],
        )
        .await?;
    let mut files = Vec::new();
    for line in run.stdout.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        // With quotepath=false, only truly odd names (quotes, control
        // chars) stay C-quoted; unescape those defensively.
        files.push(unescape_path(line));
    }
    Ok(files)
}

/// The two file contents a commit-file diff editor needs (Phase 7 part
/// 7e): `old` = the file at the commit's FIRST parent, `new` =
/// the file at the commit. Either side is empty when the file is absent
/// there (added file → empty `old`; deleted file → empty `new`; root
/// commit → empty `old`). Lossy-decoded, so binary/latin-1 renders (with
/// U+FFFD) instead of erroring — same policy as blame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommitFileSides {
    pub old: String,
    pub new: String,
}

/// `git show <rev>:<path>` contents, empty when the path is absent (or the
/// rev is bad) — the viewer shows an empty side rather than failing.
async fn show_at(exec: &GitExecutor, repo: &Path, rev: &str, path: &str) -> String {
    match exec.run_lossy(repo, &["show", &format!("{rev}:{path}")]).await {
        Ok(run) if run.code == Some(0) => run.stdout,
        _ => String::new(),
    }
}

/// Both sides of one commit's change to one file. The parent
/// is resolved with `git rev-parse <oid>^` (first parent; a root commit has
/// none, leaving `old` empty), so merges diff against what they brought in —
/// the same first-parent semantics as [`commit_file_list`].
pub async fn commit_file_sides(
    exec: &GitExecutor,
    repo: &Path,
    oid: &str,
    path: &str,
) -> Result<CommitFileSides, GitError> {
    let new = show_at(exec, repo, oid, path).await;
    let mut old = String::new();
    if let Ok(run) = exec.run(repo, &["rev-parse", "--verify", "--quiet", &format!("{oid}^")]).await {
        if run.code == Some(0) {
            let parent = run.stdout.trim().to_string();
            if !parent.is_empty() {
                old = show_at(exec, repo, &parent, path).await;
            }
        }
    }
    Ok(CommitFileSides { old, new })
}

/// Bigger files are not worth colouring, which is all this is read for.
const MAX_SIDE_BYTES: u64 = 1024 * 1024;

/// Both sides of a file's staged (HEAD to index) or unstaged (index to
/// worktree) changes, as whole texts. A side that does not exist, or that is
/// no regular file inside the repository, is empty.
pub async fn working_file_sides(
    exec: &GitExecutor,
    repo: &Path,
    staged: bool,
    path: &str,
) -> Result<CommitFileSides, GitError> {
    use std::path::Component;
    if path.is_empty() || !Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(GitError::InvalidArg("invalid path".into()));
    }
    let index = show_at(exec, repo, "", path).await;
    if staged {
        return Ok(CommitFileSides { old: show_at(exec, repo, "HEAD", path).await, new: index });
    }
    Ok(CommitFileSides { old: index, new: worktree_text(repo, path).unwrap_or_default() })
}

fn worktree_text(repo: &Path, path: &str) -> Option<String> {
    let file = repo.join(path);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    // A linked folder on the way could lead out of the repository.
    let inside = file.canonicalize().ok()?.starts_with(repo.canonicalize().ok()?);
    if !meta.is_file() || meta.len() > MAX_SIDE_BYTES || !inside {
        return None;
    }
    Some(String::from_utf8_lossy(&std::fs::read(&file).ok()?).into_owned())
}

/// Extensions of the pictures that are shown as pictures instead of as text.
const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// Bigger pictures are not shown.
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// Whether a file is shown as a picture, by its extension.
pub fn is_image_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| IMAGE_EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// Where the two sides of a picture come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFrom<'a> {
    /// The commit's first parent and the commit.
    Commit(&'a str),
    /// HEAD and the index.
    Staged,
    /// The index and the worktree.
    Unstaged,
}

/// The raw bytes of both sides of a picture. A side is `None` when the file
/// is not there, or is too big to show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageSides {
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
}

async fn blob_at(exec: &GitExecutor, repo: &Path, rev: &str, path: &str) -> Option<Vec<u8>> {
    match exec.run_bytes(repo, &["cat-file", "blob", &format!("{rev}:{path}")]).await {
        Ok((Some(0), bytes, _)) if bytes.starts_with(LFS_POINTER) => lfs_object(exec, repo, &bytes).await,
        Ok((Some(0), bytes, _)) if bytes.len() <= MAX_IMAGE_BYTES => Some(bytes),
        _ => None,
    }
}

const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// What a Git LFS pointer stands for, when it was downloaded already. Nothing
/// is downloaded only to be looked at.
async fn lfs_object(exec: &GitExecutor, repo: &Path, pointer: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(pointer).ok()?;
    let oid = text.lines().find_map(|line| line.strip_prefix("oid sha256:"))?.trim();
    if oid.len() != 64 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let run =
        exec.run(repo, &["rev-parse", "--git-common-dir"]).await.ok().filter(|run| run.code == Some(0))?;
    let common = repo.join(run.stdout.trim());
    let file = common.join("lfs").join("objects").join(&oid[0..2]).join(&oid[2..4]).join(oid);
    let meta = std::fs::metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    std::fs::read(file).ok()
}

fn worktree_bytes(repo: &Path, path: &str) -> Option<Vec<u8>> {
    let file = repo.join(path);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    let inside = file.canonicalize().ok()?.starts_with(repo.canonicalize().ok()?);
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES as u64 || !inside {
        return None;
    }
    std::fs::read(&file).ok()
}

/// Both sides of a change to a picture, as bytes.
pub async fn image_sides(
    exec: &GitExecutor,
    repo: &Path,
    from: ImageFrom<'_>,
    path: &str,
) -> Result<ImageSides, GitError> {
    use std::path::Component;
    if path.is_empty() || !Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(GitError::InvalidArg("invalid path".into()));
    }
    Ok(match from {
        ImageFrom::Commit(oid) => {
            let new = blob_at(exec, repo, oid, path).await;
            let parent = exec
                .run(repo, &["rev-parse", "--verify", "--quiet", &format!("{oid}^")])
                .await
                .ok()
                .filter(|run| run.code == Some(0))
                .map(|run| run.stdout.trim().to_string())
                .filter(|parent| !parent.is_empty());
            let old = match parent {
                Some(parent) => blob_at(exec, repo, &parent, path).await,
                None => None,
            };
            ImageSides { old, new }
        }
        ImageFrom::Staged => ImageSides {
            old: blob_at(exec, repo, "HEAD", path).await,
            new: blob_at(exec, repo, "", path).await,
        },
        ImageFrom::Unstaged => {
            ImageSides { old: blob_at(exec, repo, "", path).await, new: worktree_bytes(repo, path) }
        }
    })
}

/// The full raw commit message (subject + body + trailers) — the
/// right-panel commit detail (Phase 7 part 7e) shows it; the
/// graph feed ([`GraphRow`](crate::ops::graph::GraphRow)) carries only the
/// subject. Trailing whitespace is trimmed (git appends a newline).
pub async fn commit_message(exec: &GitExecutor, repo: &Path, oid: &str) -> Result<String, GitError> {
    let run = exec.run_ok(repo, &["show", "-s", "--format=%B", oid]).await?;
    Ok(run.stdout.trim_end().to_string())
}

/// One file's status within a commit (drives the detail's
/// `N modified + M added` summary line).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommitFileStatus {
    /// Repo-relative path (renames report the NEW path).
    pub path: String,
    /// Single letter from `git show --name-status`: M/A/D/R/C/T.
    pub status: String,
}

/// Per-file statuses of one commit's change, first-parent semantics (the
/// same `git show --first-parent` shape as [`commit_file_list`], so the
/// list and the statuses always agree — including on merge commits and
/// root commits, where show diffs against the empty tree). `-M` enables
/// rename detection; a rename line is `R<score>\t<old>\t<new>` and the
/// NEW path is kept, matching `commit_file_list`'s one-row-per-file view.
pub async fn commit_file_statuses(
    exec: &GitExecutor,
    repo: &Path,
    oid: &str,
) -> Result<Vec<CommitFileStatus>, GitError> {
    let run = exec.run_ok(repo, &[&STATUSES[..], &["--format=", oid]].concat()).await?;
    Ok(parse_statuses(&run.stdout))
}

const STATUSES: [&str; 7] =
    ["-c", "core.quotepath=false", "show", "--no-show-signature", "--name-status", "--first-parent", "-M"];

fn parse_statuses(printed: &str) -> Vec<CommitFileStatus> {
    let mut out = Vec::new();
    for line in printed.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split('\t');
        let status = fields.next().unwrap_or("");
        let path = match (fields.next(), fields.next()) {
            // Rename/copy: R100\told\tnew — keep the new path.
            (Some(_old), Some(new)) => unescape_path(new),
            (Some(p), None) => unescape_path(p),
            _ => continue,
        };
        out.push(CommitFileStatus {
            path,
            status: status.chars().next().map(String::from).unwrap_or_default(),
        });
    }
    out
}

/// What is shown of a commit next to the graph.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommitDetails {
    /// As [`commit_message`] has it.
    pub message: String,
    /// As [`commit_file_statuses`] has them. Bytes that are no UTF-8 are replaced.
    pub files: Vec<CommitFileStatus>,
}

/// Message and files of a commit with one command.
pub async fn commit_details(exec: &GitExecutor, repo: &Path, oid: &str) -> Result<CommitDetails, GitError> {
    // Lossy: a name in another encoding must not hide the message.
    let run = exec.run_ok_lossy(repo, &[&STATUSES[..], &["--format=%B%x00", oid]].concat()).await?;
    // A message cannot contain the NUL that ends it.
    let (message, files) = run.stdout.split_once('\0').unwrap_or((&run.stdout, ""));
    Ok(CommitDetails { message: message.trim_end().to_string(), files: parse_statuses(files) })
}

/// C-quoted paths (quotes, control chars) are unescaped; anything else
/// passes through (with quotepath=false only truly odd names stay quoted).
fn unescape_path(field: &str) -> String {
    if field.starts_with('"') {
        c_unescape(field)
    } else {
        field.to_string()
    }
}

/// Decode a C-quoted git path (`"a\tb\303\251"`). Input must start and
/// end with `"`; on a malformed escape the raw text is kept.
fn c_unescape(quoted: &str) -> String {
    let inner = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(quoted);
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 >= bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        match bytes[i] {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'a' => out.push(7),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'v' => out.push(11),
            b'0'..=b'7' => {
                // Up to three octal digits: `\303` style.
                let mut val = (bytes[i] - b'0') as u32;
                let mut used = 1;
                while used < 3 && i + used < bytes.len() && (b'0'..=b'7').contains(&bytes[i + used]) {
                    val = val * 8 + (bytes[i + used] - b'0') as u32;
                    used += 1;
                }
                out.push(val as u8);
                i += used - 1;
            }
            other => {
                // Unknown escape: git never emits one, but keep both
                // bytes rather than guess.
                out.push(b'\\');
                out.push(other);
            }
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE_HUNK_DIFF: &str = "diff --git a/f.txt b/f.txt\n\
index 19339a3..07b262f 100644\n\
--- a/f.txt\n\
+++ b/f.txt\n\
@@ -2,7 +2,7 @@ line1\n\
 line4\n\
-line5\n\
+line5-CHANGED\n\
 line6\n\
@@ -12,7 +12,7 @@ line11\n\
-line15\n\
+line15-CHANGED\n\
@@ -22,7 +22,7 @@ line21\n\
-line25\n\
+line25-CHANGED\n";

    #[test]
    fn parses_three_hunks_with_header() {
        let d = parse_file_diff(THREE_HUNK_DIFF);
        assert!(!d.binary);
        assert_eq!(
            d.header_lines,
            vec!["diff --git a/f.txt b/f.txt", "index 19339a3..07b262f 100644", "--- a/f.txt", "+++ b/f.txt"]
        );
        assert_eq!(d.hunks.len(), 3);
        assert_eq!(d.hunks[0].header, "@@ -2,7 +2,7 @@ line1");
        assert_eq!(d.hunks[1].lines[0], "-line15");
        assert_eq!(d.hunks[1].lines[1], "+line15-CHANGED");
    }

    #[test]
    fn patch_for_hunk_reconstructs_exact_bytes() {
        let d = parse_file_diff(THREE_HUNK_DIFF);
        let p = patch_for_hunk(&d, 1).unwrap();
        assert!(p.starts_with("diff --git a/f.txt b/f.txt\n"));
        assert!(p.contains("@@ -12,7 +12,7 @@ line11\n"));
        assert!(p.contains("-line15\n+line15-CHANGED\n"));
        // No other hunk's content leaked in.
        assert!(!p.contains("line5"));
        assert!(!p.contains("line25"));
        assert!(p.ends_with('\n'));
    }

    #[test]
    fn out_of_range_and_empty_yield_none() {
        let d = parse_file_diff(THREE_HUNK_DIFF);
        assert!(patch_for_hunk(&d, 3).is_none());
        let empty = parse_file_diff("");
        assert!(empty.hunks.is_empty());
        assert!(patch_for_hunk(&empty, 0).is_none());
    }

    #[test]
    fn new_file_and_deletion_headers_parse() {
        let new_file = "diff --git a/n.txt b/n.txt\n\
new file mode 100644\n\
index 0000000..df18cf8\n\
--- /dev/null\n\
+++ b/n.txt\n\
@@ -0,0 +1,2 @@\n\
+n1\n\
+n2\n";
        let d = parse_file_diff(new_file);
        assert_eq!(d.hunks.len(), 1);
        assert!(d.header_lines.contains(&"new file mode 100644".to_string()));
        assert!(d.header_lines.contains(&"--- /dev/null".to_string()));

        let deleted = "diff --git a/g.txt b/g.txt\n\
deleted file mode 100644\n\
--- a/g.txt\n\
+++ /dev/null\n\
@@ -1,2 +0,0 @@\n\
-g1\n\
-g2\n";
        let d = parse_file_diff(deleted);
        assert_eq!(d.hunks.len(), 1);
        assert!(d.header_lines.contains(&"+++ /dev/null".to_string()));
    }

    #[test]
    fn binary_diff_has_no_hunks() {
        let b = "diff --git a/bin.dat b/bin.dat\n\
index 9017fd9..a2f73e1 100644\n\
Binary files a/bin.dat and b/bin.dat differ\n";
        let d = parse_file_diff(b);
        assert!(d.binary);
        assert!(d.hunks.is_empty());
        assert!(patch_for_hunk(&d, 0).is_none());
    }

    #[test]
    fn crlf_content_rides_along_verbatim() {
        // A context line ending in \r must survive split/rejoin untouched.
        let d = parse_file_diff("@@ -1,1 +1,1 @@\r\n line\r\n");
        assert_eq!(d.hunks[0].lines[0], " line\r");
        let p = patch_for_hunk(&d, 0).unwrap();
        assert_eq!(p, "@@ -1,1 +1,1 @@\r\n line\r\n");
    }

    #[test]
    fn no_newline_marker_rides_along() {
        let d = parse_file_diff(
            "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n",
        );
        assert!(d.hunks[0].lines.contains(&"\\ No newline at end of file".to_string()));
        let p = patch_for_hunk(&d, 0).unwrap();
        assert!(p.contains("\\ No newline at end of file\n+b\n"));
    }

    #[test]
    fn c_unescape_table() {
        assert_eq!(c_unescape(r#""a\tb""#), "a\tb");
        assert_eq!(c_unescape(r#""a\nb""#), "a\nb");
        assert_eq!(c_unescape(r#""a\rb""#), "a\rb");
        assert_eq!(c_unescape(r#""a\\b""#), "a\\b");
        assert_eq!(c_unescape(r#""a\"b""#), "a\"b");
        assert_eq!(c_unescape(r#""\303\251""#), "é"); // UTF-8 é as octal
        assert_eq!(c_unescape(r#""\101""#), "A");
        // Unknown escape: both bytes kept.
        assert_eq!(c_unescape("\"a\\qq\""), "a\\qq");
        // Unterminated quote: raw text kept rather than panic.
        assert_eq!(c_unescape("\"x\\"), "\"x\\");
        assert_eq!(c_unescape("not quoted"), "not quoted");
    }
}
