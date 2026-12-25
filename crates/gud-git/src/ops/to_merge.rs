//! A file in conflict as text to be solved in GitGud, or the reason why not.
//!
//! Usually that is the file as it is in the folder, with the markers Git wrote:
//! what was solved in it before is simply text. Only when it cannot be read for
//! certain, or to start again, Git divides the three versions anew. No other
//! program ever decides what belongs together.

use std::path::Path;

use gud_merge::{is_marked, last_without_end, marker_size, marker_size_in, Merge, MARKER};
use serde::Serialize;

use crate::executor::{GitError, GitExecutor};
use crate::ops::conflicts::{link_on_the_way, read_if_there, Stages};
use crate::ops::ending::metadata;
use crate::ops::kept::TempFolder;
use crate::ops::stopped::{checked_out, sides_of_file, stopped, Named, StoppedKind};

/// More than this is no text that somebody reads line by line.
const MOST: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum MergeText {
    Text(Box<ToMerge>),
    /// There are only whole sides to take, and other tools.
    NotAsText(NotAsText),
}

/// For [`Merge::read`] with `marker`, and [`Merge::with_last`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToMerge {
    pub marked: String,
    pub marker: usize,
    /// The last lines of ours and of theirs, where they have no end.
    pub ours_last: Option<String>,
    pub theirs_last: Option<String>,
    pub stages: Stages,
    pub from: ReadFrom,
    /// What stopped with this conflict. `None` for a stash that did not fit, whose
    /// changes are theirs.
    pub kind: Option<StoppedKind>,
    /// Those of the file: they differ from what [`stopped`] says when several
    /// branches are merged at once. In a revert, theirs is what was before that
    /// commit.
    pub ours: Named,
    pub theirs: Named,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ReadFrom {
    /// `marked` is the file in the folder.
    Folder,
    /// Git has divided the versions anew.
    Versions {
        /// Somebody has worked in the file, and saving replaces that.
        file_was_changed: bool,
        /// What is in the folder. `None` when there is no file, or no text.
        file: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum NotAsText {
    Binary,
    /// Not UTF-8, or Git keeps it in another encoding than the folder.
    Encoding,
    /// Git keeps something else than what is in the folder, such as LFS.
    Filter(String),
    TooLarge,
    /// One side has deleted it, or it has this name on one side only.
    NotBoth,
    /// A symbolic link, or a file behind one.
    Link,
    Submodule,
    /// It was solved meanwhile.
    NoConflict,
}

/// Reads one file in conflict. With `start_again`, whatever was done in the
/// folder does not count. Changes nothing.
pub async fn to_merge(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    start_again: bool,
) -> Result<MergeText, GitError> {
    let (oids, usual, stopped) =
        tokio::try_join!(stages(exec, repo, path), attributes(exec, repo, path), stopped(exec, repo))?;
    let is_link = link_on_the_way(repo, path).map(|_| NotAsText::Link);
    let (oids, usual) = match (oids, is_link, usual) {
        (Ok(oids), None, Ok(usual)) => (oids, usual),
        (Err(reason), ..) | (_, Some(reason), _) | (.., Err(reason)) => {
            return Ok(MergeText::NotAsText(reason))
        }
    };
    let on_disk = metadata(repo, path.as_bytes())?.map_or(0, |metadata| metadata.len());
    if on_disk > MOST || is_too_large(exec, repo, &oids).await? {
        return Ok(MergeText::NotAsText(NotAsText::TooLarge));
    }
    let [base, ours, theirs] = &oids;
    let [base, ours, theirs] = match tokio::try_join!(
        version(exec, repo, path, base.as_deref()),
        version(exec, repo, path, ours.as_deref()),
        version(exec, repo, path, theirs.as_deref()),
    )? {
        (Ok(base), Ok(ours), Ok(theirs)) => [base, ours, theirs],
        (Err(reason), ..) | (_, Err(reason), _) | (.., Err(reason)) => {
            return Ok(MergeText::NotAsText(reason))
        }
    };

    let kind = stopped.as_ref().map(|stopped| stopped.kind);
    let (ours_named, theirs_named) = match stopped {
        Some(stopped) => (stopped.ours, stopped.theirs),
        None => (checked_out(exec, repo).await?, Named::default()),
    };
    let both = [&oids[1], &oids[2]].map(|oid| oid.as_deref().unwrap_or_default());
    let of_file = sides_of_file(exec, repo, path, both).await?;
    let (ours_named, theirs_named) = of_file.unwrap_or((ours_named, theirs_named));

    let marker = marker_size(&[&base, &ours, &theirs], usual);
    let bytes = read_if_there(repo, path)?;
    let file = bytes.clone().and_then(|bytes| text(bytes).ok());
    let saved = file.as_ref().map_or(marker, |file| marker_size_in(file, &[&base, &ours, &theirs], marker));
    let is_readable =
        |file: &&String| Merge::read(file, saved).is_ok_and(|merge| !merge.conflicts().is_empty());
    let (marked, marker, from) = match file.as_ref().filter(|file| !start_again && is_readable(file)) {
        Some(file) => (file.clone(), saved, ReadFrom::Folder),
        None => {
            let theirs_label = label(&theirs_named, "theirs");
            let before = || format!("parent of {theirs_label}");
            // As Git calls them. A revert goes back to what was before.
            let (base_label, theirs_label) = match kind {
                Some(StoppedKind::Revert) => (theirs_label.clone(), before()),
                Some(StoppedKind::CherryPick) => (before(), theirs_label),
                _ => ("base".into(), theirs_label),
            };
            let names = [label(&ours_named, "ours"), base_label, theirs_label];
            let marked = divide(exec, repo, [&ours, &base, &theirs], &names, marker).await?;
            let file_was_changed = !is_as_written(exec, repo, path, bytes.as_deref()).await?;
            (marked, marker, ReadFrom::Versions { file_was_changed, file })
        }
    };
    let [base, ours_oid, theirs_oid] = oids;
    let stages = Stages { base, ours: ours_oid, theirs: theirs_oid };
    let last = |version: &str| last_without_end(version).map(String::from);
    Ok(MergeText::Text(Box::new(ToMerge {
        marked,
        marker,
        ours_last: last(&ours),
        theirs_last: last(&theirs),
        stages,
        from,
        kind,
        ours: ours_named,
        theirs: theirs_named,
    })))
}

/// The contents of base, ours and theirs. There is no base when both sides have
/// added the file.
async fn stages(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
) -> Result<Result<[Option<String>; 3], NotAsText>, GitError> {
    // `<mode> SP <oid> SP <stage> TAB <path> NUL`
    let run = exec.run_ok_lossy(repo, &["--literal-pathspecs", "ls-files", "-u", "-z", "--", path]).await?;
    let mut oids = [None, None, None];
    let mut modes = Vec::new();
    for record in run.stdout.split('\0') {
        let Some((about, _)) = record.split_once('\t').filter(|(_, of)| *of == path) else { continue };
        let [mode, oid, stage] = about.split(' ').collect::<Vec<_>>()[..] else { continue };
        let stage = stage.parse::<usize>().ok().and_then(|stage| oids.get_mut(stage.wrapping_sub(1)));
        if let Some(stage) = stage {
            *stage = Some(oid.to_owned());
            modes.push(mode.to_owned());
        }
    }
    let has = |mode: &str| modes.iter().any(|other| other == mode);
    Ok(match &oids {
        [None, None, None] => Err(NotAsText::NoConflict),
        _ if has("160000") => Err(NotAsText::Submodule),
        _ if has("120000") => Err(NotAsText::Link),
        [_, Some(_), Some(_)] => Ok(oids),
        _ => Err(NotAsText::NotBoth),
    })
}

/// How long the markers in this file are, unless something forbids to treat it
/// as text.
async fn attributes(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
) -> Result<Result<usize, NotAsText>, GitError> {
    let names = ["conflict-marker-size", "filter", "merge", "working-tree-encoding"];
    let args = [&["check-attr", "-z"], &names[..], &["--", path]].concat();
    let run = exec.run_ok_lossy(repo, &args).await?;
    // <path> NUL <attribute> NUL <value> NUL
    let parts: Vec<&str> = run.stdout.split('\0').collect();
    let of = |name: &str| parts.as_chunks().0.iter().find(|[_, of, _]| *of == name).map(|part| part[2]);
    let value = |name: &str| of(name).filter(|value| !matches!(*value, "unspecified" | "unset" | "set" | ""));
    if let Some(filter) = value("filter") {
        return Ok(Err(NotAsText::Filter(filter.to_owned())));
    }
    if matches!(of("merge"), Some("unset" | "binary")) {
        return Ok(Err(NotAsText::Binary));
    }
    let is_utf8 = |name: &str| ["utf-8", "utf8"].contains(&&*name.to_ascii_lowercase());
    if value("working-tree-encoding").is_some_and(|name| !is_utf8(name)) {
        return Ok(Err(NotAsText::Encoding));
    }
    let size = value("conflict-marker-size").and_then(|size| size.parse().ok());
    Ok(Ok(size.filter(|size| *size > 0).unwrap_or(MARKER)))
}

async fn is_too_large(exec: &GitExecutor, repo: &Path, oids: &[Option<String>; 3]) -> Result<bool, GitError> {
    let oids: Vec<&str> = oids.iter().flatten().map(|oid| &**oid).collect();
    let args = ["cat-file", "--batch-check=%(objectsize)"];
    let run = exec.run_with_stdin(repo, &args, (oids.join("\n") + "\n").as_bytes()).await?;
    Ok(run.stdout.lines().any(|size| size.parse::<u64>().is_ok_and(|size| size > MOST)))
}

/// One version as Git would write it into the folder, with the line ends it has
/// there.
async fn version(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    oid: Option<&str>,
) -> Result<Result<String, NotAsText>, GitError> {
    let Some(oid) = oid else { return Ok(Ok(String::new())) };
    let args = ["cat-file", "--filters", &format!("--path={path}"), oid];
    let (code, bytes, stderr) = exec.run_bytes(repo, &args).await?;
    if code != Some(0) {
        return Err(GitError::Failed { code, stderr });
    }
    // With `ident`, Git writes the id of each version into it, and all would
    // differ there. It takes it out again when the file is staged.
    Ok(text(bytes).map(|text| text.replace(&format!("$Id: {oid} $"), "$Id$")))
}

fn text(bytes: Vec<u8>) -> Result<String, NotAsText> {
    let is_utf16 = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
    if !is_utf16 && bytes.contains(&0) {
        return Err(NotAsText::Binary);
    }
    String::from_utf8(bytes).map_err(|_| NotAsText::Encoding)
}

/// Whether the file is what Git has put there when it stopped.
async fn is_as_written(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    bytes: Option<&[u8]>,
) -> Result<bool, GitError> {
    let Some(bytes) = bytes else { return Ok(false) };
    let written = exec.run(repo, &["rev-parse", "-q", "--verify", &format!("AUTO_MERGE:{path}")]).await?;
    if written.code != Some(0) {
        return Ok(false); // an older Git does not keep it, so better ask
    }
    let args = ["hash-object", "--stdin", &format!("--path={path}")];
    Ok(exec.run_with_stdin(repo, &args, bytes).await?.stdout == written.stdout)
}

/// For the markers, which somebody may see in another editor.
fn label(named: &Named, otherwise: &str) -> String {
    let short = |oid: &String| oid.chars().take(7).collect::<String>();
    match (&named.branch, &named.oid, &named.subject) {
        (Some(branch), ..) => branch.clone(),
        (None, Some(oid), Some(subject)) => format!("{} ({subject})", short(oid)),
        (None, Some(oid), None) => short(oid),
        _ => otherwise.to_owned(),
    }
}

/// Lets Git merge ours, base and theirs, with markers of this size.
async fn divide(
    exec: &GitExecutor,
    repo: &Path,
    versions: [&str; 3],
    names: &[String; 3],
    marker: usize,
) -> Result<String, GitError> {
    let folder = TempFolder::new()?;
    let mut files = Vec::new();
    for (name, version) in ["ours", "base", "theirs"].iter().zip(versions) {
        let file = folder.file(name);
        std::fs::write(&file, version).map_err(GitError::Io)?;
        files.push(file);
    }
    let size = format!("--marker-size={marker}");
    let mut said = String::new();
    // Before 2.35, Git knows only the second one, and says so with 129.
    for style in ["--zdiff3", "--diff3"] {
        let mut args = vec!["merge-file", "-p", style, &size];
        args.extend(names.iter().flat_map(|name| ["-L", name]));
        args.extend(files.iter().map(|file| &**file));
        let (code, bytes, stderr) = exec.run_bytes(repo, &args).await?;
        match code {
            // The number of conflicts, but not more than this.
            Some(0..=127) => {
                let marked = String::from_utf8(bytes).map_err(|_| GitError::NonUtf8)?;
                if Merge::read(&marked, marker).is_err() || (code == Some(0) && is_marked(&marked, marker)) {
                    let words = "Git divided the file in a way GitGud cannot read".into();
                    return Err(GitError::InvalidArg(words));
                }
                return Ok(marked);
            }
            Some(129) => said = stderr,
            code => return Err(GitError::Failed { code, stderr }),
        }
    }
    Err(GitError::Failed { code: Some(129), stderr: said })
}
