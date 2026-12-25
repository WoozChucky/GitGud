//! Copies of work that is in no commit, made before Git throws some of it away.
//! Whoever ends an operation has seen a list of what goes. That list could be
//! wrong, and a copy cannot.
//!
//! A copy is a tree in Git's own store, with a ref below `refs/gitgud/kept/` that
//! points to the tree itself and not to a commit. So `git log --all`, branches,
//! tags and stashes do not show it, but `git gc` keeps it. A clone, a fetch and a
//! push do not take it along. **`clone --mirror`, `push --mirror` and
//! `bundle --all` do**, and a copy can have a file in it that Git ignores, such as
//! one with a password: whatever an ending replaces is kept. [`delete`] removes
//! one, and after [`DAYS`] it goes by itself with a later copy.
//!
//! - `folder/`: files as they are in the folder, byte for byte, where Git says
//!   that they are changed
//! - `index/`: what is staged
//! - `conflict/{base,ours,theirs}/`: the versions of files in conflict
//! - `commits`: commits that only this operation has, as Git stores them, and
//!   `trees/<commit>` with their files
//! - `about`: when and why
//!
//! Without GitGud, see [`way_back`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};
use crate::ops::stopped::{Named, StoppedKind};

const REFS: &str = "refs/gitgud/kept/";
/// `<id>/<when>`: the copy was found to be old then.
const OLD: &str = "refs/gitgud/old/";
/// How long a copy stays.
pub const DAYS: u64 = 30;
/// It stays for so long after it was found to be old. A clock that was wrong when
/// the copy was made, or is wrong now, does not take it away at once.
pub const MORE_DAYS: u64 = 14;
const DAY: u64 = 24 * 60 * 60;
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
pub(super) struct Precious {
    pub stored: Vec<Stored>,
    /// Path, mode and content of files in the folder.
    pub files: Vec<(Vec<u8>, &'static str, Vec<u8>)>,
    /// The newest one first.
    pub commits: Vec<String>,
}

/// Keeps it, and gives the id of the copy. Changes neither the index nor the
/// folder. No filter and no hook runs. When there is a copy, everything is in it.
pub(super) async fn keep(
    exec: &GitExecutor,
    repo: &Path,
    kind: StoppedKind,
    branch: Option<&str>,
    what: &Precious,
) -> Result<String, GitError> {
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
    bytes_of(&own, repo, &[&config[..], &ANY_NAME, &INTO_INDEX].concat(), &entries).await?;
    let mut tree = line_of(&own, repo, &[&config[..], &["write-tree"]].concat(), b"").await?;
    is_all_there(exec, repo, &tree, &entries).await?;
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

    // If that fails, the next copy tries again.
    if let Ok((copies, marks)) = refs_of(exec, repo).await {
        let steps = tidied(&copies, &marks, now);
        let _ = change_refs(exec, repo, &temp, &steps).await;
    }
    Ok(id)
}

/// Git says "Ignoring path" for a name that it does not allow, and that all went
/// well. A copy is only one when nothing is missing in it.
async fn is_all_there(exec: &GitExecutor, repo: &Path, tree: &str, entries: &[u8]) -> Result<(), GitError> {
    let listed = bytes_of(exec, repo, &["ls-tree", "-r", "-z", tree], b"").await?;
    // <mode> <type> <oid>\t<path>, and asked for was <mode> <oid> 0\t<path>
    let of = |record: &[u8], at: usize| {
        let end = record.iter().position(|byte| *byte == b'\t')?;
        let oid = String::from_utf8_lossy(&record[..end]).split(' ').nth(at)?.to_owned();
        Some((oid, record[end + 1..].to_vec()))
    };
    let there: HashSet<_> = listed.split(|byte| *byte == 0).filter_map(|record| of(record, 2)).collect();
    let mut asked = entries.split(|byte| *byte == 0).filter_map(|record| of(record, 1));
    match asked.find(|entry| !there.contains(entry)) {
        None => Ok(()),
        Some((_, path)) => {
            let path = String::from_utf8_lossy(&path).into_owned();
            Err(GitError::InvalidArg(format!("{path} could not be copied: nothing was changed")))
        }
    }
}

/// Those of these files in the folder that no copy could have, as Git allows no
/// such name.
pub(super) async fn without_a_name(
    exec: &GitExecutor,
    repo: &Path,
    paths: &[&[u8]],
    any_oid: &str,
) -> Result<HashSet<Vec<u8>>, GitError> {
    let mut entries = Vec::new();
    for path in paths {
        entries.extend_from_slice(format!("100644 {any_oid} 0\tfolder/").as_bytes());
        entries.extend_from_slice(path);
        entries.push(0);
    }
    let temp = TempFolder::new()?;
    let own = exec.clone().with_env("GIT_INDEX_FILE", temp.file("index"));
    bytes_of(&own, repo, &[&no_hooks(&temp)[..], &ANY_NAME, &INTO_INDEX].concat(), &entries).await?;
    let there = bytes_of(&own, repo, &["ls-files", "-z"], b"").await?;
    let there: HashSet<_> =
        there.split(|byte| *byte == 0).filter_map(|path| path.strip_prefix(b"folder/")).collect();
    Ok(paths.iter().filter(|path| !there.contains(*path)).map(|path| path.to_vec()).collect())
}

/// What is to be done with refs because of their age, for `git update-ref --stdin`.
/// `copies` have their object with them, and `marks` say when one was found to be
/// old: `<id>/<when>`.
fn tidied(copies: &BTreeMap<String, String>, marks: &[String], now: u64) -> String {
    let before = |days: u64| stamp(now.saturating_sub(days * DAY));
    let is_old = |id: &str| copies.contains_key(id) && id < &*before(DAYS);
    let mut steps = String::new();
    let mut marked = HashSet::new();
    for mark in marks {
        let (id, when) = mark.split_once('/').unwrap_or((mark, ""));
        if is_old(id) && when <= &*stamp(now) {
            marked.insert(id);
            if when > &*before(MORE_DAYS) {
                continue;
            }
            steps.push_str(&format!("delete {REFS}{id}\n"));
        }
        steps.push_str(&format!("delete {OLD}{mark}\n"));
    }
    for (id, oid) in copies.iter().filter(|(id, _)| is_old(id) && !marked.contains(&***id)) {
        steps.push_str(&format!("create {OLD}{id}/{} {oid}\n", stamp(now)));
    }
    steps
}

async fn change_refs(
    exec: &GitExecutor,
    repo: &Path,
    temp: &TempFolder,
    steps: &str,
) -> Result<(), GitError> {
    if !steps.is_empty() {
        let args = [&no_hooks(temp)[..], &["update-ref", "--stdin"]].concat();
        bytes_of(exec, repo, &args, steps.as_bytes()).await?;
    }
    Ok(())
}

/// Removes a copy, for example one with a password in it. Git removes the contents
/// when it tidies up, about two weeks later, or at once with `git gc --prune=now`.
pub async fn delete(exec: &GitExecutor, repo: &Path, id: &str) -> Result<(), GitError> {
    let (copies, marks) = refs_of(exec, repo).await?;
    if !copies.contains_key(id) {
        return Err(GitError::InvalidArg(format!("There is no copy {id}")));
    }
    let marks = marks.iter().filter(|mark| mark.split('/').next() == Some(id));
    let steps: String = marks.map(|mark| format!("delete {OLD}{mark}\n")).collect();
    change_refs(exec, repo, &TempFolder::new()?, &format!("{steps}delete {REFS}{id}\n")).await
}

/// How to get a copy without GitGud, as two commands for any prompt. `git archive`
/// would leave out what has the attribute `export-ignore`.
pub fn way_back(id: &str) -> String {
    format!("mkdir kept-{id}\ngit --work-tree=kept-{id} restore --source={REFS}{id} --overlay -- .")
}

const INTO_INDEX: [&str; 3] = ["update-index", "-z", "--index-info"];
/// What is there has its name already, whether other systems could have it or not.
const ANY_NAME: [&str; 4] = ["-c", "core.protectNTFS=false", "-c", "core.protectHFS=false"];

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

/// Whether [`keep`] could have made this name: `20261225-083000-0a1b2c`. Others
/// are not touched and not read.
fn is_id(name: &str) -> bool {
    let is_part =
        |part: &str, length: usize, is: fn(&u8) -> bool| part.len() == length && part.bytes().all(|b| is(&b));
    match name.split('-').collect::<Vec<_>>()[..] {
        [day, time, unique] => {
            is_part(day, 8, u8::is_ascii_digit)
                && is_part(time, 6, u8::is_ascii_digit)
                && is_part(unique, 6, |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        }
        _ => false,
    }
}

/// The copies by their ids, with their objects, and the marks of old ones.
async fn refs_of(
    exec: &GitExecutor,
    repo: &Path,
) -> Result<(BTreeMap<String, String>, Vec<String>), GitError> {
    let args = ["for-each-ref", "--format=%(objecttype) %(objectname) %(refname)", REFS, OLD];
    let refs = line_of(exec, repo, &args, b"").await?;
    let mut copies = BTreeMap::new();
    let mut marks = Vec::new();
    for (oid, name) in refs.lines().filter_map(|line| line.strip_prefix("tree ")?.split_once(' ')) {
        if let Some(id) = name.strip_prefix(REFS).filter(|id| is_id(id)) {
            copies.insert(id.to_owned(), oid.to_owned());
        } else if let Some(mark) = name.strip_prefix(OLD) {
            marks.extend(mark.split_once('/').filter(|(id, _)| is_id(id)).map(|_| mark.to_owned()));
        }
    }
    Ok((copies, marks))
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
    for (id, tree) in refs_of(exec, repo).await?.0.into_iter().rev() {
        let args = ["ls-tree", "-r", "-z", "--name-only", &tree, "folder/", "index/", "conflict/"];
        let asked = format!("{tree}:about\n{tree}:commits\n");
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
            id,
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
    /// Where it is, as it was asked for.
    pub folder: String,
    /// A new one at the newest commit of the copy, if it has any.
    pub branch: Option<String>,
    /// Files that could not have their own name on this system, or not beside
    /// another one that differs only in case.
    pub renamed: Vec<Renamed>,
}

/// Both from the folder it was brought back to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Renamed {
    pub path: String,
    pub to: String,
}

/// A file of a copy, and where it goes.
struct Entry {
    /// Such as `index`, or `index (2)` when that has the name already.
    part: String,
    path: String,
    mode: String,
    oid: String,
}

/// Writes everything of a copy into the folder `to`, which must not be there yet
/// or be empty, and makes a branch for its commits. Nothing else is touched:
/// what is taken from there, and into which file, is for the user to say. When it
/// fails, nothing is left of it.
pub async fn bring_back(
    exec: &GitExecutor,
    repo: &Path,
    id: &str,
    to: &Path,
) -> Result<BroughtBack, GitError> {
    let missing = || GitError::InvalidArg(format!("There is no copy {id}"));
    let tree = refs_of(exec, repo).await?.0.remove(id).ok_or_else(missing)?;
    let folder = to.to_string_lossy().into_owned();
    let to = place_for(to)?;
    let args = ["ls-tree", "-r", "-z", &tree, "folder/", "index/", "conflict/"];
    let (entries, renamed) = named(&bytes_of(exec, repo, &args, b"").await?)?;

    let there = to.ancestors().find(|folder| folder.is_dir()).unwrap_or(&to);
    // A name that nobody has, on the same disk.
    let beside = if there == to { to.parent().unwrap_or(&to) } else { there };
    let name = format!(".gitgud-{}", uuid::Uuid::new_v4().simple());
    let mut new = beside.join(&name);
    if std::fs::create_dir(&new).is_err() {
        // Not everybody may write beside it.
        new = there.join(&name);
        std::fs::create_dir(&new).map_err(GitError::Io)?;
    }
    let _made = Made(vec![new.clone()]);
    let mut parts: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    entries.iter().for_each(|entry| parts.entry(&entry.part).or_default().push(entry));
    for (part, entries) in parts {
        let folder = new.join(part);
        // What was in the folder has to come back byte for byte, and the rest as Git
        // would write it. When a filter does not work any more, that is as it is too.
        if part.starts_with("folder") || written_by_git(exec, repo, &folder, &entries).await.is_err() {
            let _ = std::fs::remove_dir_all(&folder);
            written(exec, repo, &folder, &entries).await?;
        }
    }

    let branch = commits_back(exec, repo, id, &tree).await?;
    if let Err(error) = put_there(&new, &to) {
        if let Some((branch, _)) = branch.filter(|(_, is_new)| *is_new) {
            let _ = exec.run(repo, &["update-ref", "-d", &format!("refs/heads/{branch}")]).await;
        }
        return Err(GitError::Io(error));
    }
    Ok(BroughtBack { folder, branch: branch.map(|(name, _)| name), renamed })
}

/// Removes what it has a list of, the last one first.
struct Made(Vec<PathBuf>);

impl Drop for Made {
    fn drop(&mut self) {
        self.0.iter().rev().for_each(|path| drop(std::fs::remove_dir_all(path)));
    }
}

/// The folder with its real name, unless nothing may be written there.
fn place_for(to: &Path) -> Result<PathBuf, GitError> {
    let refused = |why: &str| Err(GitError::InvalidArg(format!("{} {why}", to.display())));
    if !to.is_absolute() {
        return refused("is not a full path to a folder");
    }
    let full = std::path::absolute(to).map_err(GitError::Io)?;
    // Through links, as far as it is there.
    let Some(there) = full.ancestors().find(|folder| folder.symlink_metadata().is_ok()) else {
        return refused("is on no disk");
    };
    let real = plain(there.canonicalize().map_err(GitError::Io)?);
    let to_make = full.strip_prefix(there).unwrap_or(Path::new(""));
    let full = if to_make.as_os_str().is_empty() { real } else { real.join(to_make) };
    let is_of_git = |folder: &Path| {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        // One can have any name.
        let has_all = || folder.join("HEAD").is_file() && folder.join("objects").is_dir();
        is_dot_git(&name) || (has_all() && folder.join("refs").is_dir())
    };
    if full.ancestors().any(is_of_git) {
        return refused("is where Git keeps its own files");
    }
    match std::fs::read_dir(&full) {
        Ok(mut entries) => match entries.next() {
            Some(_) => refused("is not empty"),
            None => Ok(full),
        },
        Err(_) if to_make.as_os_str().is_empty() => refused("is not a folder"),
        Err(_) => Ok(full),
    }
}

/// Without `\\?\`, which Git does not know.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(rest) => PathBuf::from(format!(r"\\{rest}")),
            None => PathBuf::from(rest),
        },
        None => path,
    }
}

/// Moves what is in the folder `new` into `to`. All or nothing.
fn put_there(new: &Path, to: &Path) -> std::io::Result<()> {
    let folders: Vec<_> = to.ancestors().take_while(|folder| !folder.exists()).map(PathBuf::from).collect();
    let mut made = Made(folders.into_iter().rev().collect());
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(new)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        moved(&entry.path(), &target)?;
        made.0.push(target);
    }
    made.0.clear();
    Ok(())
}

/// A virus scanner can still be reading what is new.
fn moved(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        match std::fs::rename(from, to) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
    std::fs::rename(from, to)
}

/// The files that `git ls-tree` lists, with names that this system can have. One
/// that would replace another goes into a part of its own.
fn named(listed: &[u8]) -> Result<(Vec<Entry>, Vec<Renamed>), GitError> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut renamed = Vec::new();
    let folded = |path: String| if cfg!(target_os = "linux") { path } else { path.to_lowercase() };
    // Files, and the folders they are in.
    let (mut files, mut folders) = (HashSet::new(), HashSet::new());
    for record in listed.split(|byte| *byte == 0) {
        // <mode> <type> <oid>\t<path>
        let Some(at) = record.iter().position(|byte| *byte == b'\t') else { continue };
        let about = String::from_utf8_lossy(&record[..at]).into_owned();
        let [mode, _, oid] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let Some((part, path)) = own_path(&record[at + 1..]) else { continue };
        let bytes = &record[at + 2 + part.len()..];
        let own = bytes.split(|byte| *byte == b'/').map(name_for).collect::<Option<Vec<_>>>();
        let is_part =
            matches!(&*part, "folder" | "index" | "conflict/base" | "conflict/ours" | "conflict/theirs");
        let cannot = || GitError::InvalidArg(format!("{part}/{path} cannot be in a folder"));
        let own = own.filter(|_| is_part).ok_or_else(cannot)?.join("/");
        let is_free = |part: &String| {
            let key = folded(format!("{part}/{own}"));
            !files.contains(&key)
                && !folders.contains(&key)
                && !key.match_indices('/').any(|(at, _)| files.contains(&key[..at]))
        };
        let parts = std::iter::once(part.clone()).chain((2..).map(|n| format!("{part} ({n})")));
        let to = parts.into_iter().find(is_free).unwrap_or_default();
        let key = folded(format!("{to}/{own}"));
        folders.extend(key.match_indices('/').map(|(at, _)| key[..at].to_owned()));
        files.insert(key);
        if (&to, &own) != (&part, &path) {
            renamed.push(Renamed { path: format!("{part}/{path}"), to: format!("{to}/{own}") });
        }
        entries.push(Entry { part: to, path: own, mode: mode.into(), oid: oid.into() });
    }
    Ok((entries, renamed))
}

/// Git allows no such name, so none is in a copy that was made here.
fn is_dot_git(name: &str) -> bool {
    name.split(':').next().unwrap_or(name).trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git")
}

/// Windows has a meaning of its own for these, whatever follows a dot.
pub(super) fn is_device(name: &str) -> bool {
    let name = name.split(['.', ':']).next().unwrap_or(name).trim_end().to_ascii_lowercase();
    let is_numbered =
        |of: &str| name.strip_prefix(of).is_some_and(|number| matches!(number.as_bytes(), [b'0'..=b'9']));
    matches!(&*name, "aux" | "con" | "nul" | "prn" | "conin$" | "conout$")
        || is_numbered("com")
        || is_numbered("lpt")
}

/// A name for a file or a folder on this system. What it cannot have is written as
/// `%3A`. `None` for one that would lead somewhere else.
fn name_for(bytes: &[u8]) -> Option<String> {
    let escaped = |text: &str| text.bytes().map(|byte| format!("%{byte:02X}")).collect::<String>();
    let mut name = String::new();
    for chunk in bytes.utf8_chunks() {
        name.push_str(chunk.valid());
        name.extend(chunk.invalid().iter().map(|byte| format!("%{byte:02X}")));
    }
    if matches!(&*name, "" | "." | "..") || is_dot_git(&name) {
        return None;
    }
    if !cfg!(windows) {
        return Some(name);
    }
    let is_refused = |c: char| c < ' ' || "<>:\"|?*\\".contains(c);
    let mut own: String = name
        .chars()
        .map(|c| if is_refused(c) { escaped(c.encode_utf8(&mut [0; 4])) } else { c.into() })
        .collect();
    if own.ends_with(['.', ' ']) {
        let last = own.split_off(own.len() - 1);
        own.push_str(&escaped(&last));
    }
    Some(if is_device(&own) { format!("_{own}") } else { own })
}

/// Writes these files as they are in Git's store.
async fn written(exec: &GitExecutor, repo: &Path, folder: &Path, entries: &[&Entry]) -> Result<(), GitError> {
    // A few at a time, as they can be large.
    for some in entries.chunks(50) {
        let asked: String = some.iter().map(|entry| format!("{}\n", entry.oid)).collect();
        let printed = bytes_of(exec, repo, &["cat-file", "--batch"], asked.as_bytes()).await?;
        for (Entry { path, mode, oid, .. }, (_, object)) in some.iter().zip(objects(&printed)) {
            // Of a submodule there is only the id of its commit.
            let module = format!("Subproject commit {oid}\n").into_bytes();
            let content = if mode == "160000" { Some(&*module) } else { object };
            let missing = || GitError::InvalidArg(format!("{path} is not in the copy"));
            let file = folder.join(path);
            std::fs::create_dir_all(file.parent().unwrap_or(folder)).map_err(GitError::Io)?;
            let mut file = std::fs::File::create_new(file).map_err(GitError::Io)?;
            std::io::Write::write_all(&mut file, content.ok_or_else(missing)?).map_err(GitError::Io)?;
        }
    }
    Ok(())
}

/// Writes them as Git would, with line ends and filters. A link is a text with the
/// place it leads to: nothing may be written through it.
async fn written_by_git(
    exec: &GitExecutor,
    repo: &Path,
    folder: &Path,
    entries: &[&Entry],
) -> Result<(), GitError> {
    let (modules, files): (Vec<&Entry>, Vec<&Entry>) =
        entries.iter().partition(|entry| entry.mode == "160000");
    let files = files.iter().map(|entry| (&*entry.mode, &*entry.oid, entry.path.as_bytes()));
    write_out(exec, repo, folder, files).await?;
    written(exec, repo, folder, &modules).await
}

/// Lets Git write contents that it has into another folder.
pub(super) async fn write_out(
    exec: &GitExecutor,
    repo: &Path,
    folder: &Path,
    files: impl Iterator<Item = (&str, &str, &[u8])>,
) -> Result<(), GitError> {
    let mut asked = Vec::new();
    for (mode, oid, path) in files {
        asked.extend_from_slice(format!("{mode} {oid} 0\t").as_bytes());
        asked.extend_from_slice(path);
        asked.push(0);
    }
    if asked.is_empty() {
        return Ok(());
    }
    let temp = TempFolder::new()?;
    let own = exec.clone().with_env("GIT_INDEX_FILE", temp.file("index"));
    let config =
        [&no_hooks(&temp)[..], &ANY_NAME, &["-c", "core.longPaths=true", "-c", "core.symlinks=false"]];
    let config = config.concat();
    bytes_of(&own, repo, &[&config[..], &INTO_INDEX].concat(), &asked).await?;
    let prefix = format!("--prefix={}/", folder.display());
    bytes_of(&own, repo, &[&config[..], &["checkout-index", "-a", "-q", &prefix]].concat(), b"").await?;
    Ok(())
}

/// Gives the name of the branch, and whether it is new.
async fn commits_back(
    exec: &GitExecutor,
    repo: &Path,
    id: &str,
    tree: &str,
) -> Result<Option<(String, bool)>, GitError> {
    let asked = format!("{tree}:commits\n");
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
    // Not in a folder of its own: with a branch `kept` there can be no `kept/…`.
    for branch in std::iter::once(format!("kept-{id}")).chain((2..10).map(|n| format!("kept-{id}-{n}"))) {
        let name = format!("refs/heads/{branch}");
        let there = exec.run(repo, &["rev-parse", "-q", "--verify", &name]).await?;
        if there.code != Some(0) {
            exec.run_ok(repo, &["branch", "--no-track", &branch, &newest]).await?;
            return Ok(Some((branch, true)));
        }
        if there.stdout.trim() == newest {
            return Ok(Some((branch, false)));
        }
    }
    Err(GitError::InvalidArg(format!("There are branches kept-{id} already")))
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
