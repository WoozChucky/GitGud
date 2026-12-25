//! Copies of work that is in no commit, made before Git throws some of it away.
//! Whoever ends an operation has seen a list of what goes. That list could be
//! wrong, and a copy cannot.
//!
//! A copy is a tree in Git's own store, with a ref below `refs/gitgud/kept/` that
//! points to the tree itself and not to a commit. So `git log --all`, branches,
//! tags and stashes do not show it, and clones do not get it, but `git gc` keeps
//! it. After [`DAYS`] it goes with the next copy.
//!
//! - `folder/`: files as they are in the folder, byte for byte, where they
//!   differ from the index
//! - `index/`: what is staged
//! - `conflict/{base,ours,theirs}/`: the versions of files in conflict
//! - `commits`: commits that only this operation has, as Git stores them, and
//!   `trees/<commit>` with their files
//! - `about`: when and why
//!
//! Without GitGud: `git archive --format=zip -o kept.zip refs/gitgud/kept/<id>`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};
use crate::ops::stopped::{Named, StoppedKind};

const REFS: &str = "refs/gitgud/kept/";
/// How long a copy stays.
pub const DAYS: u64 = 30;
/// A larger file is left out, and so is what does not fit any more. Git needs
/// about a second for 35 MB, and somebody waits. What is staged is already in
/// Git's store, so its size does not matter.
pub(super) const MOST_OF_ONE: u64 = 16 * 1024 * 1024;
pub(super) const MOST: u64 = 64 * 1024 * 1024;

/// A folder that goes when it is no longer needed.
pub(super) struct TempFolder {
    folder: PathBuf,
    /// A setting: there is nothing in that folder.
    no_hooks: String,
}

impl TempFolder {
    pub fn new() -> Result<Self, GitError> {
        let folder = std::env::temp_dir().join(format!("gitgud-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).map_err(GitError::Io)?;
        let no_hooks = format!("core.hooksPath={}", folder.join("no hooks").display());
        Ok(Self { folder, no_hooks })
    }

    pub fn file(&self, name: &str) -> String {
        self.folder.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What a git command prints, for paths and contents that need not be UTF-8.
/// Reads while it writes: with long lists both sides could wait otherwise.
pub(super) async fn bytes_of(
    exec: &GitExecutor,
    repo: &Path,
    args: &[&str],
    input: &[u8],
) -> Result<Vec<u8>, GitError> {
    let mut all = Vec::new();
    let add = async { |piece: &[u8]| all.extend_from_slice(piece) };
    match exec.run_reading(repo, args, input, add, std::future::pending()).await? {
        Some((Some(0), _)) => Ok(all),
        Some((code, stderr)) => Err(GitError::Failed { code, stderr }),
        None => Err(GitError::Failed { code: None, stderr: String::new() }),
    }
}

/// The same for an answer of one line.
async fn line_of(exec: &GitExecutor, repo: &Path, args: &[&str], input: &[u8]) -> Result<String, GitError> {
    Ok(String::from_utf8_lossy(&bytes_of(exec, repo, args, input).await?).trim().to_owned())
}

/// The objects that `git cat-file --batch` prints, in their order, each with its
/// id. One that is not there has no content.
fn objects(mut printed: &[u8]) -> Vec<(String, Option<&[u8]>)> {
    let mut all = Vec::new();
    while let Some(end) = printed.iter().position(|byte| *byte == b'\n') {
        // <oid> <type> <size>, or <what was asked> missing
        let about = String::from_utf8_lossy(&printed[..end]);
        printed = &printed[end + 1..];
        let size = about.rsplit(' ').next().and_then(|size| size.parse::<usize>().ok());
        let object = size.and_then(|size| printed.get(..size));
        printed = object.and_then(|object| printed.get(object.len() + 1..)).unwrap_or(printed);
        all.push((about.split(' ').next().unwrap_or_default().to_owned(), object));
    }
    all
}

/// Something that Git has in its store already.
pub(super) struct Stored {
    /// Such as `index`.
    pub part: &'static str,
    pub path: Vec<u8>,
    pub mode: String,
    pub oid: String,
}

/// What is to be kept.
#[derive(Default)]
pub(super) struct Precious {
    pub stored: Vec<Stored>,
    /// Path, mode and content of files in the folder.
    pub files: Vec<(Vec<u8>, &'static str, Vec<u8>)>,
    /// The newest one first.
    pub commits: Vec<String>,
}

/// Keeps it, and gives the id of the copy, or `None` when there is nothing.
/// Changes neither the index nor the folder. No filter and no hook runs.
pub(super) async fn keep(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    branch: Option<&str>,
    what: &Precious,
) -> Result<Option<String>, GitError> {
    if what.stored.is_empty() && what.files.is_empty() && what.commits.is_empty() {
        return Ok(None);
    }
    let temp = TempFolder::new()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let unique = uuid::Uuid::new_v4().simple().to_string();
    let id = format!("{}-{}", stamp(now), &unique[..6]);

    let commits = (what.commits.join("\n") + "\n").into_bytes();
    let commits = match what.commits.is_empty() {
        true => Vec::new(),
        false => bytes_of(exec, repo, &["cat-file", "--batch"], &commits).await?,
    };
    if objects(&commits).iter().filter(|(_, commit)| commit.is_some()).count() != what.commits.len() {
        return Err(GitError::InvalidArg("A commit could not be read for the copy".into()));
    }
    let about = About {
        kind: kind.command().into(),
        at: now,
        folder: repo.to_string_lossy().into_owned(),
        branch: branch.map(String::from),
    };
    let about = about.write();
    let contents = what.files.iter().map(|(_, _, content)| &**content).chain([about.as_bytes(), &commits]);
    let blobs = store(exec, repo, &temp, contents).await?;

    let mut entries = Vec::new();
    let mut add = |mode: &str, oid: &str, name: &str, path: &[u8]| {
        entries.extend_from_slice(format!("{mode} {oid} 0\t{name}").as_bytes());
        entries.extend_from_slice(path);
        entries.push(0);
    };
    let (files, rest) = blobs.split_at(what.files.len());
    for ((path, mode, _), oid) in what.files.iter().zip(files) {
        add(mode, oid, "folder/", path);
    }
    for Stored { part, path, mode, oid } in &what.stored {
        add(mode, oid, &format!("{part}/"), path);
    }
    let names = ["about", "commits"].into_iter().zip(rest);
    names.filter(|(name, _)| *name == "about" || !commits.is_empty()).for_each(|(name, oid)| {
        add("100644", oid, name, b"");
    });
    // An index of its own, and no hook hears of it.
    let own = exec.clone().with_env("GIT_INDEX_FILE", temp.file("index"));
    let config = no_hooks(&temp);
    bytes_of(&own, repo, &[&config[..], &["update-index", "-z", "--index-info"]].concat(), &entries).await?;
    let mut tree = line_of(&own, repo, &[&config[..], &["write-tree"]].concat(), b"").await?;
    if !what.commits.is_empty() {
        // The files of a commit are a tree already, which only needs a name.
        let asked: String = what.commits.iter().map(|oid| format!("{oid}^{{tree}}\n")).collect();
        let trees =
            line_of(exec, repo, &["cat-file", "--batch-check=%(objectname)"], asked.as_bytes()).await?;
        let trees = what.commits.iter().zip(trees.lines());
        let trees: String = trees.map(|(oid, tree)| format!("040000 tree {tree}\t{oid}\n")).collect();
        let trees = line_of(exec, repo, &["mktree"], trees.as_bytes()).await?;
        let top = line_of(exec, repo, &["ls-tree", &tree], b"").await?;
        let top = format!("{top}\n040000 tree {trees}\ttrees\n");
        tree = line_of(exec, repo, &["mktree"], top.as_bytes()).await?;
    }
    // The empty one says that it must not be there yet.
    let refs = format!("{REFS}{id}");
    line_of(exec, repo, &[&config[..], &["update-ref", &refs, &tree, ""]].concat(), b"").await?;

    let too_old = format!("{REFS}{}", stamp(now - DAYS * 24 * 60 * 60));
    let all = refs_of(exec, repo).await.unwrap_or_default();
    let old: String =
        all.iter().filter(|name| **name < too_old).map(|name| format!("delete {name}\n")).collect();
    if !old.is_empty() {
        // If that fails, the next copy tries again.
        let _ =
            line_of(exec, repo, &[&config[..], &["update-ref", "--stdin"]].concat(), old.as_bytes()).await;
    }
    Ok(Some(id))
}

/// For commands of which nobody has to hear, and an index that is one file.
fn no_hooks(temp: &TempFolder) -> [&str; 6] {
    ["-c", &temp.no_hooks, "-c", "core.fsmonitor=false", "-c", "core.splitIndex=false"]
}

/// Puts contents into Git's store as they are, all in one go: a process or a file
/// for each would take a while on Windows.
async fn store(
    exec: &GitExecutor,
    repo: &Path,
    temp: &TempFolder,
    contents: impl Iterator<Item = &[u8]>,
) -> Result<Vec<String>, GitError> {
    let mut stream = Vec::new();
    let mut count = 0;
    for content in contents {
        count += 1;
        stream.extend_from_slice(format!("blob\nmark :{count}\ndata {}\n", content.len()).as_bytes());
        stream.extend_from_slice(content);
        stream.push(b'\n');
    }
    stream.extend_from_slice(b"done\n");
    let marks = format!("--export-marks={}", temp.file("marks"));
    // One pack instead of a file for each, and quick rather than small.
    let args = ["-c", "fastimport.unpackLimit=1", "-c", "core.compression=1"];
    let args = [&no_hooks(temp)[..], &args, &["fast-import", "--quiet", "--done", &marks]].concat();
    bytes_of(exec, repo, &args, &stream).await?;
    // :<number> <oid>
    let marks = std::fs::read_to_string(temp.file("marks")).map_err(GitError::Io)?;
    let marks: HashMap<&str, &str> = marks.lines().filter_map(|line| line.split_once(' ')).collect();
    let oids = (1..=count).map(|n| marks.get(&*format!(":{n}")).map(|oid| (*oid).to_owned()));
    let missing = || GitError::InvalidArg("Git did not say what it has stored".into());
    oids.collect::<Option<_>>().ok_or_else(missing)
}

/// `20261225-083000`, in UTC, so that names are in the order of time.
fn stamp(seconds: u64) -> String {
    let (days, time) = (seconds / 86400, seconds % 86400);
    // Years that begin in March have their odd day at the end.
    let day = days + 719_468;
    let (era, of_era) = (day / 146_097, day % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    let year = year + era * 400 + next;
    format!("{year:04}{month:02}{date:02}-{:02}{:02}{:02}", time / 3600, time / 60 % 60, time % 60)
}

#[derive(Default)]
struct About {
    kind: String,
    at: u64,
    folder: String,
    branch: Option<String>,
}

impl About {
    fn write(&self) -> String {
        let About { kind, at, folder, branch } = self;
        let branch = branch.iter().map(|branch| format!("branch {branch}\n")).collect::<String>();
        format!("kind {kind}\nat {at}\nfolder {folder}\n{branch}")
    }

    fn read(text: &str) -> Self {
        let mut about = About::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once(' ')) {
            match name {
                "kind" => about.kind = value.into(),
                "at" => about.at = value.parse().unwrap_or_default(),
                "folder" => about.folder = value.into(),
                "branch" => about.branch = Some(value.into()),
                _ => {}
            }
        }
        about
    }
}

async fn refs_of(exec: &GitExecutor, repo: &Path) -> Result<Vec<String>, GitError> {
    let refs = line_of(exec, repo, &["for-each-ref", "--format=%(refname)", REFS], b"").await?;
    Ok(refs.lines().map(String::from).collect())
}

/// A copy that is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub id: String,
    /// Such as `cherry-pick`: what was ended then.
    pub kind: String,
    /// In seconds since 1970.
    pub at: u64,
    /// The folder of the worktree.
    pub folder: String,
    pub branch: Option<String>,
    pub files: Vec<String>,
    /// The newest one first.
    pub commits: Vec<Named>,
}

/// All copies in this repository, the newest one first.
pub async fn kept(exec: &GitExecutor, repo: &Path) -> Result<Vec<Kept>, GitError> {
    let mut all = Vec::new();
    for name in refs_of(exec, repo).await?.into_iter().rev() {
        let args = ["ls-tree", "-r", "-z", "--name-only", &name, "folder/", "index/", "conflict/"];
        let asked = format!("{name}:about\n{name}:commits\n");
        let (paths, texts) = tokio::try_join!(
            bytes_of(exec, repo, &args, b""),
            bytes_of(exec, repo, &["cat-file", "--batch"], asked.as_bytes()),
        )?;
        let texts = objects(&texts);
        let text = |at: usize| texts.get(at).and_then(|(_, text)| *text).unwrap_or_default();
        let about = About::read(&String::from_utf8_lossy(text(0)));
        let mut files: Vec<String> =
            paths.split(|byte| *byte == 0).filter_map(own_path).map(|(_, path)| path).collect();
        files.sort_unstable();
        files.dedup();
        all.push(Kept {
            id: name.trim_start_matches(REFS).to_owned(),
            kind: about.kind,
            at: about.at,
            folder: about.folder,
            branch: about.branch,
            files,
            commits: commits_in(text(1)).into_iter().map(|(named, _)| named).collect(),
        });
    }
    Ok(all)
}

/// The part of a copy that a path is in, and its path in the repository.
fn own_path(path: &[u8]) -> Option<(String, String)> {
    let path = String::from_utf8_lossy(path).into_owned();
    let depth = if path.starts_with("conflict/") { 2 } else { 1 };
    let (at, _) = path.match_indices('/').nth(depth - 1)?;
    Some((path[..at].to_owned(), path[at + 1..].to_owned()))
}

/// The commits in what `cat-file --batch` has printed, with their contents.
fn commits_in(printed: &[u8]) -> Vec<(Named, &[u8])> {
    let named = |(oid, commit): (String, Option<&'_ [u8]>)| {
        let text = String::from_utf8_lossy(commit?).into_owned();
        let subject = text.split_once("\n\n").and_then(|(_, words)| words.lines().next()).map(String::from);
        Some(Named { branch: None, oid: Some(oid), subject })
    };
    let commits = objects(printed).into_iter();
    commits.filter_map(|(oid, commit)| Some((named((oid, commit))?, commit?))).collect()
}

/// Where a copy was brought back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BroughtBack {
    /// A new one at the newest commit of the copy, if it has any.
    pub branch: Option<String>,
}

/// Writes everything of a copy into the folder `to`, which must not be there yet
/// or be empty, and makes a branch for its commits. Nothing else is touched:
/// what is taken from there, and into which file, is for the user to say.
pub async fn bring_back(
    exec: &GitExecutor,
    repo: &Path,
    id: &str,
    to: &Path,
) -> Result<BroughtBack, GitError> {
    let name = format!("{REFS}{id}");
    if std::fs::read_dir(to).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(GitError::InvalidArg(format!("{} is not empty", to.display())));
    }
    let args = ["ls-tree", "-r", "-z", &name, "folder/"];
    let listed = bytes_of(exec, repo, &args, b"").await?;
    std::fs::create_dir_all(to).map_err(GitError::Io)?;
    let mut entries = Vec::new();
    for record in listed.split(|byte| *byte == 0) {
        // <mode> <type> <oid>\t<path>
        let Some(at) = record.iter().position(|byte| *byte == b'\t') else { continue };
        let about = String::from_utf8_lossy(&record[..at]).into_owned();
        let [_, "blob", oid] = about.split(' ').collect::<Vec<_>>()[..] else { continue }; // a submodule
        let Some((_, path)) = own_path(&record[at + 1..]) else { continue };
        entries.push((path, oid.to_owned()));
    }
    // A few at a time, as they can be large.
    for some in entries.chunks(50) {
        let asked: String = some.iter().map(|(_, oid)| format!("{oid}\n")).collect();
        let printed = bytes_of(exec, repo, &["cat-file", "--batch"], asked.as_bytes()).await?;
        for ((path, _), (_, object)) in some.iter().zip(objects(&printed)) {
            if !Path::new(path).components().all(|part| matches!(part, Component::Normal(_))) {
                return Err(GitError::InvalidArg(format!("{path} would be outside of the folder")));
            }
            let missing = || GitError::InvalidArg(format!("{path} is not in the copy"));
            let file = to.join("folder").join(path);
            std::fs::create_dir_all(file.parent().unwrap_or(to)).map_err(GitError::Io)?;
            std::fs::write(file, object.ok_or_else(missing)?).map_err(GitError::Io)?;
        }
    }
    // The rest as Git would write it there.
    let temp = TempFolder::new()?;
    let config = no_hooks(&temp);
    for (at, part) in ["index", "conflict/base", "conflict/ours", "conflict/theirs"].iter().enumerate() {
        let tree = format!("{name}:{part}");
        if exec.run(repo, &["rev-parse", "-q", "--verify", &tree]).await?.code != Some(0) {
            continue;
        }
        let own = exec.clone().with_env("GIT_INDEX_FILE", temp.file(&at.to_string()));
        bytes_of(&own, repo, &[&config[..], &["read-tree", &tree]].concat(), b"").await?;
        let prefix = format!("--prefix={}/", to.join(part).display());
        bytes_of(&own, repo, &[&config[..], &["checkout-index", "-a", "-q", &prefix]].concat(), b"").await?;
    }
    Ok(BroughtBack { branch: commits_back(exec, repo, id, &name).await? })
}

async fn commits_back(
    exec: &GitExecutor,
    repo: &Path,
    id: &str,
    name: &str,
) -> Result<Option<String>, GitError> {
    let asked = format!("{name}:commits\n");
    let printed = bytes_of(exec, repo, &["cat-file", "--batch"], asked.as_bytes()).await?;
    let Some(commits) = objects(&printed).first().and_then(|(_, commits)| *commits) else { return Ok(None) };
    let commits = commits_in(commits);
    let Some(newest) = commits.first().and_then(|(named, _)| named.oid.clone()) else { return Ok(None) };
    if exec.run(repo, &["cat-file", "-e", &format!("{newest}^{{commit}}")]).await?.code != Some(0) {
        // Git has tidied up since. Each comes back with the id it had.
        for (_, commit) in commits.iter().rev() {
            bytes_of(exec, repo, &["hash-object", "-t", "commit", "-w", "--stdin"], commit).await?;
        }
    }
    let branch = format!("kept/{id}");
    let there = exec.run(repo, &["rev-parse", "-q", "--verify", &format!("refs/heads/{branch}")]).await?;
    if there.stdout.trim() != newest {
        exec.run_ok(repo, &["branch", "--no-track", &branch, &newest]).await?;
    }
    Ok(Some(branch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_in_the_order_of_time() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(951_782_399), "20000228-235959");
        assert_eq!(stamp(951_782_400), "20000229-000000");
        assert_eq!(stamp(1_798_761_599), "20261231-235959");
        assert_eq!(stamp(1_798_761_600), "20270101-000000");
    }
}
