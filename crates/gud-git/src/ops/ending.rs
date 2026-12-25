//! Ends a merge, revert, cherry-pick or rebase that waits for somebody, without
//! throwing away own work that nobody was asked about.
//!
//! What `--abort` and `--skip` of Git do with work that is not part of the
//! operation (tried with Git 2.52, see `tests/ending.rs`):
//!
//! - After a merge, revert or cherry-pick they are a `git reset --merge`. That
//!   keeps changes which are not staged. It throws away **everything staged**
//!   without a word: a change from before the merge that was staged since, and
//!   a new file, which is then nowhere any more. When a file was changed again
//!   after it was staged, Git refuses and changes nothing, but not when the file
//!   is gone and only the index still has the text.
//! - After a rebase it is a `git reset --hard`. All changes of tracked files go
//!   without a word, and so do new files that were staged, commits made
//!   meanwhile, and changes that Git was told not to look at.
//! - A file that Git does not know is never replaced: Git refuses. One that is
//!   **ignored** is replaced without a word.
//! - After several commits, `--abort` takes back those that are done as well.
//!   When somebody has made a commit by hand, it does nothing, warns and says
//!   that it went well.
//! - With `submodule.recurse`, changes inside of submodules go too. Hence it is
//!   switched off here.
//! - What `--autostash` put away comes back. When it does not fit, Git says so
//!   and keeps it in the list of stashes.
//!
//! So [`loses`] compares contents: what is proven to come from a commit or from
//! Git's own merge is nobody's work, and everything else is named. [`abort`] and
//! [`skip`] want consent for exactly that, make a [copy](super::kept), take own
//! files out of the index where that saves them, and only then run Git.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::kept::{bytes_of, keep, Precious, Stored, MOST, MOST_OF_ONE};
use crate::ops::stopped::{checked_out, find, is_still, Found, Named, StoppedKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Back to where the operation began.
    Abort,
    /// Leaves this commit out and applies what is still to come. Only for reverts
    /// and cherry-picks.
    Skip,
}

/// What somebody has done in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    /// Solved its conflict, or begun to.
    Solution,
    Changed,
    /// Only the index has it: the file is gone, or has other text by now.
    Staged,
    Deleted,
    /// Git ignores the file, and would write another one in its place.
    InTheWay,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct LostFile {
    pub path: String,
    pub work: Work,
}

/// What would be gone from the folder, the index and the branches. All of it
/// is in the copy, except for `not_kept`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Losses {
    pub files: Vec<LostFile>,
    /// The newest one first.
    pub commits: Vec<Named>,
    /// Changed files that are too large for the copy.
    pub not_kept: Vec<String>,
    /// Stands for the contents of all that. To agree is to give it back.
    pub seen: String,
}

impl Losses {
    pub fn is_nothing(&self) -> bool {
        self.files.is_empty() && self.commits.is_empty() && self.not_kept.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct Ended {
    pub run: GitRun,
    /// The id of the copy, see [`kept`](super::kept). `None` when there was
    /// nothing to keep.
    pub kept: Option<String>,
}

enum Consent<'a> {
    To(Option<&'a str>),
    /// For the commands that cannot ask yet. There is the copy.
    NotAsked,
}

pub async fn loses(exec: &GitExecutor, repo: &Path, kind: StoppedKind, how: How) -> Result<Losses, GitError> {
    Ok(look(&exec.for_reading(), repo, kind, how).await?.map(|seen| seen.losses).unwrap_or_default())
}

/// Goes back to where the operation began. `agreed` is [`Losses::seen`] of what
/// was shown. When something would be lost and that does not match any more,
/// nothing is done.
pub async fn abort(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    agreed: Option<&str>,
) -> Result<Ended, GitError> {
    end(exec, repo, kind, How::Abort, Consent::To(agreed)).await
}

/// See [`How::Skip`], and [`abort`] for `agreed`.
pub async fn skip(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    agreed: Option<&str>,
) -> Result<Ended, GitError> {
    end(exec, repo, kind, How::Skip, Consent::To(agreed)).await
}

pub(super) async fn abort_unasked(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
) -> Result<Ended, GitError> {
    end(exec, repo, kind, How::Abort, Consent::NotAsked).await
}

async fn end(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    how: How,
    consent: Consent<'_>,
) -> Result<Ended, GitError> {
    // `git reset` and others would open it for nothing.
    let exec = &exec.clone().with_env("GIT_EDITOR", ":");
    let command = kind.command();
    let step = if how == How::Abort { "--abort" } else { "--skip" };
    let args = ["-c", "submodule.recurse=false", command, step];
    let Some(mut seen) = look(exec, repo, kind, how).await? else {
        // Git says so itself.
        return Ok(Ended { run: exec.run(repo, &args).await?, kept: None });
    };
    if let Consent::To(agreed) = consent {
        if !seen.losses.is_nothing() && agreed != Some(&*seen.losses.seen) {
            return Err(GitError::InvalidArg(would_be_lost(&seen.losses)));
        }
    }
    let branch = match seen.found.of_rebase("head-name") {
        Some(name) => name.strip_prefix("refs/heads/").map(String::from),
        None => checked_out(exec, repo).await?.branch,
    };
    let precious = read_all(repo, std::mem::take(&mut seen.precious))?;
    let kept = keep(exec, repo, kind, branch.as_deref(), &precious).await?;
    drop(precious); // it can be large

    unstage(exec, repo, &seen).await?;
    let mut run = match &seen.by_hand {
        // Git would only warn that somebody has made a commit.
        Some(start) => {
            let reset = ["-c", "submodule.recurse=false", "reset", "--merge", start];
            let run = exec.run(repo, &reset).await?;
            if run.code == Some(0) {
                exec.run_ok(repo, &[command, "--quit"]).await?;
            }
            run
        }
        None => exec.run(repo, &args).await?,
    };
    let still = find(exec, repo).await?;
    if run.code != Some(0) && still.as_ref().is_some_and(|still| still.is_same(&seen.found)) {
        stage_again(exec, repo, &seen).await?;
    }
    if run.code == Some(0) && how == How::Abort && still.is_some() {
        run.code = Some(1);
        run.stderr.push_str("\nIt is still in progress.\n");
    }
    Ok(Ended { run, kept })
}

fn would_be_lost(losses: &Losses) -> String {
    let files = losses.files.iter().map(|file| file.path.clone());
    let commits = losses.commits.iter().map(|commit| {
        let oid = commit.oid.as_deref().unwrap_or_default();
        format!("{} {}", oid.get(..8).unwrap_or(oid), commit.subject.as_deref().unwrap_or_default())
    });
    let mut text = String::from("This would be lost:");
    files.chain(commits).for_each(|line| text.extend(["\n", &line]));
    if !losses.not_kept.is_empty() {
        text.push_str("\nToo large for a copy:");
        losses.not_kept.iter().for_each(|line| text.extend(["\n", line]));
    }
    text
}

/// Mode and id of a content.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Content {
    mode: String,
    oid: String,
}

const SUBMODULE: &str = "160000";

impl Content {
    /// `None` when there is no file.
    fn new(mode: &str, oid: &str) -> Option<Self> {
        (mode != "000000").then(|| Self { mode: mode.into(), oid: oid.into() })
    }
}

/// All that is known about a path. A content of `None` means that it has none.
#[derive(Default)]
struct File {
    head: Option<Content>,
    /// `None` also when it is in conflict.
    index: Option<Content>,
    /// The versions of a conflict, by their stage.
    stages: Vec<(char, Content)>,
    /// `Some` when it differs from the index, with what is there.
    folder: Option<Option<Content>>,
    /// Only its name is staged: `git add -N`.
    is_only_name: bool,
    /// Git was told not to look at it, with the flag for that.
    hidden: Option<&'static str>,
    /// Contents that come from a commit or from Git's own merge.
    known: HashSet<Option<Content>>,
    /// What an abort puts there, when that is not what HEAD has.
    target: Option<Option<Content>>,
    /// The operation has written or deleted it.
    is_touched: bool,
    /// There was a conflict, which is solved.
    was_in_conflict: bool,
}

impl File {
    fn is_known(&self, content: &Option<Content>) -> bool {
        *content == self.head || self.known.contains(content)
    }

    fn target(&self) -> &Option<Content> {
        self.target.as_ref().unwrap_or(&self.head)
    }
}

/// A file to take out of the index, and what belongs there if Git refuses.
struct Own {
    path: Vec<u8>,
    index: Option<Content>,
    head: Option<Content>,
    is_only_name: bool,
    hidden: Option<&'static str>,
}

/// What is to be kept, with files that are not read yet.
#[derive(Default)]
struct ToKeep {
    stored: Vec<Stored>,
    files: Vec<Vec<u8>>,
    commits: Vec<String>,
}

struct Seen {
    found: Found,
    losses: Losses,
    own: Vec<Own>,
    precious: ToKeep,
    /// The commit to go back to, when Git would not do it.
    by_hand: Option<String>,
    /// What stands for no object in this repository.
    no_oid: String,
}

fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|byte| *byte == 0).filter(|record| !record.is_empty())
}

/// Splits `<about>\t<path>`.
fn about_and_path(record: &[u8]) -> Option<(String, &[u8])> {
    let at = record.iter().position(|byte| *byte == b'\t')?;
    Some((String::from_utf8_lossy(&record[..at]).into_owned(), &record[at + 1..]))
}

/// The first `count` words, and what follows them.
fn words(record: &[u8], count: usize) -> Option<(Vec<&str>, &[u8])> {
    let mut parts = record.splitn(count + 1, |byte| *byte == b' ');
    let words = parts.by_ref().take(count).map(|word| std::str::from_utf8(word).ok());
    let words = words.collect::<Option<Vec<_>>>()?;
    Some((words, parts.next()?))
}

fn text(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// `None` for a name that this system cannot have.
fn in_folder(repo: &Path, path: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(repo.join(std::ffi::OsStr::from_bytes(path)))
    }
    #[cfg(not(unix))]
    std::str::from_utf8(path).ok().map(|path| repo.join(path))
}

/// Only "not there" means that. A file that cannot be read is an error, or it
/// would count as deleted.
pub(super) fn metadata(repo: &Path, path: &[u8]) -> Result<Option<std::fs::Metadata>, GitError> {
    use std::io::ErrorKind::{InvalidFilename, NotADirectory, NotFound};
    let Some(file) = in_folder(repo, path) else { return Ok(None) };
    match std::fs::symlink_metadata(file) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if matches!(error.kind(), NotFound | NotADirectory | InvalidFilename) => Ok(None),
        Err(error) => Err(GitError::Io(error)),
    }
}

async fn look(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    how: How,
) -> Result<Option<Seen>, GitError> {
    if how == How::Skip && !matches!(kind, StoppedKind::Revert | StoppedKind::CherryPick) {
        return Err(GitError::InvalidArg(format!("a {} has nothing to skip", kind.command())));
    }
    let found = find(exec, repo).await?;
    is_still(found.as_ref(), kind)?;
    let Some(found) = found else { return Ok(None) };
    let resets_files = kind == StoppedKind::Rebase;

    let head = exec.run_ok(repo, &["rev-parse", "HEAD"]).await?.stdout.trim().to_owned();
    let sequencer = |name: &str| {
        let text = std::fs::read_to_string(found.git_dir.join("sequencer").join(name)).ok()?;
        Some(text.trim().to_owned()).filter(|text| !text.is_empty())
    };
    let missing = || GitError::InvalidArg("Git has no note of where this began: nothing was changed".into());
    let (target, by_hand) = match (kind, how) {
        (StoppedKind::Rebase, _) => (found.of_rebase("orig-head").ok_or_else(missing)?, None),
        (StoppedKind::CherryPick | StoppedKind::Revert, How::Abort) => match sequencer("head") {
            Some(start) => {
                let is_moved = sequencer("abort-safety").as_ref() != Some(&head);
                let args = ["merge-base", "--is-ancestor", &start, &head];
                // On another branch by now, there is nothing to go back to.
                let is_elsewhere = is_moved && exec.run(repo, &args).await?.code != Some(0);
                let to = if is_elsewhere { head.clone() } else { start };
                (to.clone(), is_moved.then_some(to))
            }
            None => (head.clone(), None),
        },
        _ => (head.clone(), None),
    };

    let has_modes = exec.run(repo, &["config", "--type=bool", "core.fileMode"]).await?;
    let has_modes = has_modes.stdout.trim() != "false";
    let files = read_files(exec, repo, &found, &target, has_modes).await?;
    let is_in_conflict = found.oid.is_some() && found.of_rebase("amend").is_none();

    let mut lost: BTreeMap<Vec<u8>, (Work, String)> = BTreeMap::new();
    let mut own = Vec::new();
    let mut precious = ToKeep::default();
    for (path, file) in &files {
        // Everything goes into the copy that differs from HEAD, also what is no
        // loss by the rules below: they could be wrong.
        for (stage, content) in &file.stages {
            let part = ["conflict/base", "conflict/ours", "conflict/theirs"];
            let part = part[(*stage as usize - '1' as usize).min(2)];
            precious.stored.push(stored(part, path, content));
        }
        if let Some(content) = file.index.as_ref().filter(|_| file.index != file.head && !file.is_only_name) {
            precious.stored.push(stored("index", path, content));
        }
        if let Some(Some(content)) = &file.folder {
            if content.mode != SUBMODULE {
                precious.files.push(path.clone());
            }
        }

        let is_conflict = !file.stages.is_empty();
        let is_staged = !is_conflict && file.index != file.head;
        let is_new = file.head.is_none() && file.target().is_none();
        let is_own_index = is_staged && !file.is_only_name && !file.is_known(&file.index);
        let is_gone = matches!(file.folder, Some(None));
        // Whether the file stays as it is when it is not staged any more.
        let stays_unstaged = if resets_files { is_new } else { !file.is_touched && file.target.is_none() };
        let is_unstaged = stays_unstaged
            && (file.is_only_name || (is_own_index && !is_gone && (resets_files || file.folder.is_none())));
        if is_unstaged {
            let (index, head) = (file.index.clone(), file.head.clone());
            let (is_only_name, hidden) = (file.is_only_name, file.hidden);
            own.push(Own { path: path.clone(), index, head, is_only_name, hidden });
        }

        let folder = file.folder.as_ref();
        // Git does not refuse when a submodule has gone on to another commit.
        let is_only_in_index = file
            .index
            .as_ref()
            .is_some_and(|content| is_gone || (content.mode == SUBMODULE && folder.is_some()));
        let is_own_folder = folder.is_some_and(|content| !file.is_known(content));
        // Both are a deletion when they have no content.
        let work_of = |content: &Option<Content>| match content {
            None => Work::Deleted,
            Some(_) if is_conflict || (file.was_in_conflict && is_in_conflict) => Work::Solution,
            Some(_) => Work::Changed,
        };
        let is_only_mode = |content: &Content| {
            let before = file.head.as_ref().map_or("100644", |head| &head.mode);
            !has_modes && content.mode != before && content.mode != SUBMODULE
        };
        let work = if is_unstaged {
            // What the folder has is safe. The index can have had something else,
            // or the only note that the file can be executed.
            let is_lost = |content: &Content| folder.is_some() || is_only_mode(content);
            (!file.is_only_name && file.index.as_ref().is_some_and(is_lost)).then_some(Work::Staged)
        } else if is_own_index && is_only_in_index {
            Some(Work::Staged)
        } else if resets_files || is_conflict {
            let folder = folder.filter(|_| is_own_folder).map(work_of);
            folder.or_else(|| is_own_index.then(|| work_of(&file.index)))
        } else {
            // When the file differs from the index, Git refuses, or leaves it.
            let is_reset = is_own_index && (folder.is_none() || is_gone);
            let is_back = is_gone && is_own_folder && file.index != *file.target();
            match () {
                () if is_reset => Some(work_of(&file.index)),
                () if is_back => Some(Work::Deleted),
                // Only its name is staged, but the operation has done something here.
                () if file.is_only_name => Some(Work::Changed),
                () => None,
            }
        };
        if let Some(work) = work {
            lost.insert(path.clone(), (work, format!("{:?} {:?}", file.index, file.folder)));
        }
    }
    let stay: HashSet<&[u8]> = own.iter().map(|own| &*own.path).collect();
    for InTheWay { path, instead_of, content, is_ignored } in in_the_way(exec, repo, &files).await? {
        let file = &files[&instead_of];
        let is_back = resets_files || (file.index != *file.target() && !stay.contains(&*instead_of));
        // When Git knows nothing of a file, it refuses.
        if is_ignored && is_back && !file.is_known(&content) {
            lost.insert(path.clone(), (Work::InTheWay, format!("{content:?}")));
        }
        precious.files.push(path);
    }
    precious.files.sort_unstable();
    precious.files.dedup();

    let commits = own_commits(exec, repo, &found, &head, &target).await?;
    precious.commits = commits.iter().filter_map(|(named, _)| named.oid.clone()).collect();
    let commits: Vec<Named> =
        commits.into_iter().filter(|(_, is_copy)| !is_copy).map(|(named, _)| named).collect();

    let not_kept = leave_out_large(repo, &mut precious.files)?;
    let mut seen = DefaultHasher::new();
    let oids: Vec<_> = commits.iter().map(|commit| &commit.oid).collect();
    (kind.command(), how, &head, &target, &lost, oids, &not_kept).hash(&mut seen);
    let losses = Losses {
        files: lost.iter().map(|(path, (work, _))| LostFile { path: text(path), work: *work }).collect(),
        commits,
        not_kept: not_kept.iter().map(|path| text(path)).collect(),
        seen: format!("{:016x}", seen.finish()),
    };
    let no_oid = "0".repeat(head.len());
    Ok(Some(Seen { found, losses, own, precious, by_hand, no_oid }))
}

fn stored(part: &'static str, path: &[u8], content: &Content) -> Stored {
    Stored { part, path: path.to_vec(), mode: content.mode.clone(), oid: content.oid.clone() }
}

type Files = BTreeMap<Vec<u8>, File>;

/// Every file for which the index, the folder, the target or something that was
/// merged is not as HEAD.
async fn read_files(
    exec: &GitExecutor,
    repo: &Path,
    found: &Found,
    target: &str,
    has_modes: bool,
) -> Result<Files, GitError> {
    let status = [
        "status",
        "--porcelain=v2",
        "-z",
        "--no-renames",
        "--untracked-files=no",
        "--ignore-submodules=dirty",
    ];
    let flags = ["ls-files", "-v", "-s", "-z"];
    let solved = ["ls-files", "--resolve-undo", "-z"];
    let (status, flags, solved, theirs) = tokio::try_join!(
        bytes_of(exec, repo, &status, b""),
        bytes_of(exec, repo, &flags, b""),
        bytes_of(exec, repo, &solved, b""),
        theirs(exec, repo, found),
    )?;
    let mut files = Files::new();
    // With the mode that status gives.
    let mut to_hash: Vec<(Vec<u8>, String)> = Vec::new();
    let mut moved_modules = Vec::new();
    for record in records(&status) {
        // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
        // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
        if let Some((words, path)) = words(record, 8).filter(|(words, _)| words[0] == "1") {
            let [_, xy, sub, head_mode, index_mode, mode, head, index] = words[..] else { continue };
            let mut file = File {
                head: Content::new(head_mode, head),
                index: Content::new(index_mode, index),
                ..File::default()
            };
            match &xy[1..] {
                "." => {}
                "D" => file.folder = Some(None),
                // What is changed inside of it stays there.
                _ if sub.starts_with('S') => {
                    if sub[1..].starts_with('C') {
                        moved_modules.push(path.to_vec());
                    }
                }
                change => {
                    file.is_only_name = change == "A";
                    to_hash.push((path.to_vec(), mode.into()));
                }
            }
            files.insert(path.to_vec(), file);
        } else if let Some((words, path)) = words(record, 10).filter(|(words, _)| words[0] == "u") {
            let stages: Vec<_> = ('1'..='3')
                .zip(words[3..6].iter().zip(&words[7..10]))
                .filter_map(|(stage, (mode, oid))| Some((stage, Content::new(mode, oid)?)))
                .collect();
            let of = |wanted| stages.iter().find(|(stage, _)| *stage == wanted);
            let of = |wanted| of(wanted).map(|(_, content)| content.clone());
            let known = stages.iter().map(|(_, content)| Some(content.clone())).chain([of('2'), of('3')]);
            let file = File { head: of('2'), known: known.collect(), is_touched: true, ..File::default() };
            files.insert(path.to_vec(), File { stages, folder: Some(None), ..file });
            if words[2] == "N..." {
                to_hash.push((path.to_vec(), words[6].into()));
            }
        }
    }
    for record in records(&solved) {
        // <mode> <oid> <stage>\t<path>
        let Some((about, path)) = about_and_path(record) else { continue };
        let Some(file) = files.get_mut(path) else { continue };
        let [mode, oid, stage] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        // Whether a side had none is in the diff with it.
        if stage != "1" || file.head.is_some() {
            file.known.insert(Content::new(mode, oid));
        }
        (file.was_in_conflict, file.is_touched) = (true, true);
    }

    let written = differences(exec, repo, "AUTO_MERGE").await?;
    let is_exact = written.is_some();
    let mut others = vec![(written, true, false)];
    for revision in &theirs {
        others.push((differences(exec, repo, revision).await?, !is_exact, false));
    }
    others.push((Some(differences(exec, repo, target).await?.ok_or_else(no_target)?), false, true));
    for (differences, is_touched, is_target) in others {
        for (path, before, after) in differences.unwrap_or_default() {
            // Git's status had nothing to say about it, so the index is as HEAD.
            let is_as_head = File { index: before.clone(), ..File::default() };
            let file = files.entry(path).or_insert(is_as_head);
            file.head = before;
            file.is_touched |= is_touched;
            if is_target {
                file.target = Some(after.clone());
            }
            file.known.insert(after);
        }
    }

    for record in records(&flags) {
        // <flag> <mode> <oid> <stage>\t<path>
        let Some((about, path)) = about_and_path(record) else { continue };
        let [flag, mode, oid, _] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let hidden = match flag {
            "S" | "s" => "--skip-worktree",
            _ if flag.bytes().all(|byte| byte.is_ascii_lowercase()) => "--assume-unchanged",
            _ => continue,
        };
        // In a sparse checkout most of them are not there, and nobody has
        // deleted them.
        let is_there = metadata(repo, path)?.is_some_and(|metadata| !metadata.is_dir());
        if mode == SUBMODULE || (!is_there && !files.contains_key(path) && hidden == "--skip-worktree") {
            continue;
        }
        let index = Content::new(mode, oid);
        let is_as_head = || File { head: index.clone(), index: index.clone(), ..File::default() };
        let file = files.entry(path.to_vec()).or_insert_with(is_as_head);
        file.hidden = Some(hidden);
        file.folder = Some(None);
        if is_there {
            to_hash.push((path.to_vec(), mode.into()));
        }
    }

    let paths: Vec<&[u8]> = to_hash.iter().map(|(path, _)| &**path).collect();
    let contents = contents(exec, repo, &paths).await?;
    for ((path, mode), oid) in to_hash.iter().zip(contents) {
        let Some(file) = files.get_mut(path) else { continue };
        let mut content = oid.map(|oid| Content { mode: mode.clone(), oid });
        // Here a file cannot tell its mode, so it has the one that was meant.
        if let Some(content) = content.as_mut().filter(|_| !has_modes) {
            let all = [&file.index, &file.head].into_iter().chain(&file.known).flatten();
            let same = all.into_iter().find(|other| other.oid == content.oid);
            content.mode = same.map_or(mode, |same| &same.mode).clone();
        }
        let is_as_index = content.is_some() && content == file.index && !file.is_only_name;
        file.folder = (!is_as_index).then_some(content);
    }
    for path in moved_modules {
        let Some(file) = files.get_mut(&path).filter(|file| !file.is_known(&file.index)) else { continue };
        file.folder = Some(Content::new(SUBMODULE, "another"));
    }
    Ok(files)
}

fn no_target() -> GitError {
    GitError::InvalidArg("The commit where this began cannot be read: nothing was changed".into())
}

/// What the operation brings in, besides what HEAD has.
async fn theirs(exec: &GitExecutor, repo: &Path, found: &Found) -> Result<Vec<String>, GitError> {
    let mut all = found.merged.clone();
    let Some(oid) = &found.oid else { return Ok(all) };
    if found.kind == StoppedKind::Revert {
        let parents = exec.run(repo, &["rev-parse", &format!("{oid}^@")]).await?;
        all.extend(parents.stdout.lines().filter(|_| parents.code == Some(0)).map(String::from));
    } else if !all.contains(oid) {
        all.push(oid.clone());
    }
    Ok(all)
}

type Difference = (Vec<u8>, Option<Content>, Option<Content>);

/// Paths with what they are in HEAD and there. `None` when that is not there.
async fn differences(
    exec: &GitExecutor,
    repo: &Path,
    revision: &str,
) -> Result<Option<Vec<Difference>>, GitError> {
    let args = ["diff-tree", "-r", "-z", "--raw", "--no-abbrev", "--no-renames", "HEAD", revision, "--"];
    let printed = match bytes_of(exec, repo, &args, b"").await {
        Err(GitError::Failed { .. }) => return Ok(None),
        printed => printed?,
    };
    let mut parts = records(&printed);
    let mut all = Vec::new();
    while let Some((about, path)) = parts.next().zip(parts.next()) {
        // :<mode> <mode> <oid> <oid> <status>
        let about = String::from_utf8_lossy(about);
        let [mode, other_mode, oid, other, _] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let before = Content::new(mode.trim_start_matches(':'), oid);
        all.push((path.to_vec(), before, Content::new(other_mode, other)));
    }
    Ok(Some(all))
}

/// The ids that these files would have in Git, or `None` where there is none.
async fn contents(exec: &GitExecutor, repo: &Path, paths: &[&[u8]]) -> Result<Vec<Option<String>>, GitError> {
    let mut all = Vec::new();
    let mut asked = Vec::new();
    for path in paths {
        let metadata = metadata(repo, path)?;
        all.push(match metadata {
            None => None,
            Some(metadata) if metadata.is_dir() => None,
            // Git would read the file that it leads to.
            Some(metadata) if metadata.is_symlink() => {
                let to = in_folder(repo, path).map(std::fs::read_link).transpose().map_err(GitError::Io)?;
                Some(format!("link to {}", to.unwrap_or_default().display()))
            }
            Some(_) => {
                asked.extend_from_slice(path);
                asked.push(b'\n');
                Some(String::new())
            }
        });
    }
    if asked.is_empty() {
        return Ok(all);
    }
    let printed = bytes_of(exec, repo, &["hash-object", "--stdin-paths"], &asked).await?;
    let printed = String::from_utf8_lossy(&printed);
    let mut oids = printed.lines();
    for content in all.iter_mut().flatten().filter(|content| content.is_empty()) {
        let missing = || GitError::InvalidArg("Git did not say what is in a file".into());
        *content = oids.next().ok_or_else(missing)?.to_owned();
    }
    Ok(all)
}

/// A file that Git does not have, where it would write one.
struct InTheWay {
    path: Vec<u8>,
    /// The same path, or it is a folder with a file in it, or the other way round.
    instead_of: Vec<u8>,
    content: Option<Content>,
    is_ignored: bool,
}

async fn in_the_way(exec: &GitExecutor, repo: &Path, files: &Files) -> Result<Vec<InTheWay>, GitError> {
    let mut all: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let is_in_index =
        |path: &[u8]| files.get(path).is_some_and(|file| file.index.is_some() || !file.stages.is_empty());
    for (path, file) in files {
        let Some(target) = file.target() else { continue };
        let is_missing = matches!(file.folder, Some(None));
        if target.mode == SUBMODULE || (is_in_index(path) && !is_missing) {
            continue;
        }
        match metadata(repo, path)? {
            Some(metadata) if metadata.is_dir() => {
                let mut inside = Vec::new();
                files_in(repo, path, &mut inside)?;
                all.extend(
                    inside.into_iter().filter(|inside| !is_in_index(inside)).map(|at| (at, path.clone())),
                );
            }
            Some(_) => all.push((path.clone(), path.clone())),
            // One of its folders could be a file.
            None => {
                let ends = path.iter().enumerate().filter(|(_, byte)| **byte == b'/').map(|(at, _)| at);
                for folder in ends.map(|end| &path[..end]) {
                    let is_file = metadata(repo, folder)?.is_some_and(|metadata| !metadata.is_dir());
                    if is_file && !is_in_index(folder) {
                        all.push((folder.to_vec(), path.clone()));
                    }
                }
            }
        }
    }
    if all.is_empty() {
        return Ok(Vec::new());
    }
    let paths: Vec<&[u8]> = all.iter().map(|(path, _)| &**path).collect();
    let contents = contents(exec, repo, &paths).await?;
    let asked = [paths.join(&0), vec![0]].concat();
    let ignored = match bytes_of(exec, repo, &["check-ignore", "--no-index", "-z", "--stdin"], &asked).await {
        Err(GitError::Failed { code: Some(1), .. }) => Vec::new(), // none of them
        ignored => ignored?,
    };
    let ignored: HashSet<&[u8]> = records(&ignored).collect();
    let all = all.iter().zip(contents).map(|((path, instead_of), oid)| {
        let mode = files[instead_of].target().as_ref().map_or("100644", |target| &target.mode);
        InTheWay {
            path: path.clone(),
            instead_of: instead_of.clone(),
            content: oid.map(|oid| Content { mode: mode.into(), oid }),
            is_ignored: ignored.contains(&**path),
        }
    });
    Ok(all.collect())
}

fn files_in(repo: &Path, folder: &[u8], all: &mut Vec<Vec<u8>>) -> Result<(), GitError> {
    let Some(at) = in_folder(repo, folder) else { return Ok(()) };
    for entry in std::fs::read_dir(at).map_err(GitError::Io)? {
        let entry = entry.map_err(GitError::Io)?;
        let path = [folder, b"/", entry.file_name().as_encoded_bytes()].concat();
        // A link is a file, whatever it leads to.
        match entry.file_type().map_err(GitError::Io)?.is_dir() {
            true => files_in(repo, &path, all)?,
            false => all.push(path),
        }
    }
    Ok(())
}

/// The commits that nothing would lead to afterwards, the newest one first, and
/// whether each is only a copy: a rebase has made it of one that comes back.
async fn own_commits(
    exec: &GitExecutor,
    repo: &Path,
    found: &Found,
    head: &str,
    target: &str,
) -> Result<Vec<(Named, bool)>, GitError> {
    if head == target {
        return Ok(Vec::new());
    }
    // The branch itself goes back too.
    let own = checked_out(exec, repo).await?.branch.map(|branch| format!("--exclude={branch}"));
    let onto = found.of_rebase("onto");
    let mut args = vec!["log", "-z", "--no-show-signature", "--format=%H%x00%s", "HEAD", "--not", target];
    args.extend(onto.as_deref());
    args.extend(own.as_deref());
    args.extend(["--branches", "--tags", "--remotes", "--"]);
    let run = exec.run_ok_lossy(repo, &args).await?;
    let mut parts = run.stdout.split('\0').filter(|part| !part.is_empty());
    let mut commits = Vec::new();
    while let Some((oid, subject)) = parts.next().zip(parts.next()) {
        commits.push(Named { branch: None, oid: Some(oid.into()), subject: Some(subject.into()) });
    }
    if commits.is_empty() || found.kind != StoppedKind::Rebase {
        return Ok(commits.into_iter().map(|commit| (commit, false)).collect());
    }
    // `=` has the same changes as one on the other side.
    let both = format!("{target}...HEAD");
    let same = async |side: &str| {
        let args =
            ["log", "-z", "--no-show-signature", "--cherry-mark", side, "--format=%m%H %B", &both, "--"];
        let run = exec.run_ok_lossy(repo, &args).await?;
        let same = run.stdout.split('\0').filter_map(|record| record.strip_prefix('=')?.split_once(' '));
        Ok::<_, GitError>(same.map(|(oid, words)| (oid.to_owned(), words.to_owned())).collect::<Vec<_>>())
    };
    let words: HashSet<String> = same("--left-only").await?.into_iter().map(|(_, words)| words).collect();
    let copies: HashMap<String, String> = same("--right-only").await?.into_iter().collect();
    let is_copy = |commit: &Named| {
        let own = commit.oid.as_ref().and_then(|oid| copies.get(oid));
        own.is_some_and(|own| words.contains(own))
    };
    Ok(commits
        .into_iter()
        .map(|commit| (is_copy(&commit), commit))
        .map(|(is, commit)| (commit, is))
        .collect())
}

/// Takes the largest ones out until the rest fits, and gives them.
fn leave_out_large(repo: &Path, files: &mut Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>, GitError> {
    let mut sizes = Vec::new();
    for path in files.iter() {
        sizes.push((metadata(repo, path)?.map_or(0, |metadata| metadata.len()), path.clone()));
    }
    sizes.sort_unstable();
    let mut sum = 0;
    let large = sizes.into_iter().filter_map(|(size, path)| {
        sum += size;
        (size > MOST_OF_ONE || sum > MOST).then_some(path)
    });
    let mut large: Vec<_> = large.collect();
    large.sort_unstable();
    files.retain(|path| large.binary_search(path).is_err());
    Ok(large)
}

fn read_all(repo: &Path, what: ToKeep) -> Result<Precious, GitError> {
    let mut files = Vec::new();
    for path in what.files {
        let Some(metadata) = metadata(repo, &path)? else { continue };
        let Some(at) = in_folder(repo, &path).filter(|_| !metadata.is_dir()) else { continue };
        let (mode, content) = if metadata.is_symlink() {
            let to = std::fs::read_link(at).map_err(GitError::Io)?;
            ("120000", to.into_os_string().into_encoded_bytes())
        } else {
            (mode_of(&metadata), std::fs::read(at).map_err(GitError::Io)?)
        };
        files.push((path, mode, content));
    }
    Ok(Precious { stored: what.stored, files, commits: what.commits })
}

#[cfg(unix)]
fn mode_of(metadata: &std::fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o100 != 0 {
        "100755"
    } else {
        "100644"
    }
}

#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> &'static str {
    "100644"
}

async fn unstage(exec: &GitExecutor, repo: &Path, seen: &Seen) -> Result<(), GitError> {
    put_into_index(exec, repo, seen, |own| own.head.as_ref()).await
}

/// Git has refused, so nothing may be different.
async fn stage_again(exec: &GitExecutor, repo: &Path, seen: &Seen) -> Result<(), GitError> {
    put_into_index(exec, repo, seen, |own| own.index.as_ref()).await?;
    let paths = |is: &dyn Fn(&Own) -> bool| {
        seen.own
            .iter()
            .filter(|own| is(own))
            .flat_map(|own| [&own.path[..], b"\0"].concat())
            .collect::<Vec<_>>()
    };
    let named = paths(&|own| own.is_only_name);
    if !named.is_empty() {
        let args = ["add", "-f", "-N", "--pathspec-from-file=-", "--pathspec-file-nul"];
        bytes_of(exec, repo, &[&["--literal-pathspecs"], &args[..]].concat(), &named).await?;
    }
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let hidden = paths(&|own| own.hidden == Some(flag));
        if !hidden.is_empty() {
            bytes_of(exec, repo, &["update-index", flag, "-z", "--stdin"], &hidden).await?;
        }
    }
    Ok(())
}

async fn put_into_index(
    exec: &GitExecutor,
    repo: &Path,
    seen: &Seen,
    content: impl Fn(&Own) -> Option<&Content>,
) -> Result<(), GitError> {
    if seen.own.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::new();
    for own in &seen.own {
        let (mode, oid) = content(own).map_or(("0", &*seen.no_oid), |content| (&content.mode, &content.oid));
        entries.extend_from_slice(format!("{mode} {oid} 0\t").as_bytes());
        entries.extend_from_slice(&own.path);
        entries.push(0);
    }
    bytes_of(exec, repo, &["update-index", "-z", "--index-info"], &entries).await?;
    // It only looks at the files again, and says which are changed.
    exec.run(repo, &["update-index", "-q", "--refresh"]).await?;
    Ok(())
}
