//! Throwing away unstaged work. This cannot be undone, so nothing is deleted
//! but the files that were named, and none of them before it is known that the
//! rest works.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::executor::{GitError, GitExecutor};
use crate::ops::staging::run_on_paths;

const SUBMODULE: &str = "160000";

/// What the status says about a file of the index.
struct Tracked<'a> {
    /// The flags of the index and of the folder.
    xy: &'a str,
    index_mode: &'a str,
    folder_mode: &'a str,
}

impl Tracked<'_> {
    /// Git finds a folder where its file should be, or nothing. It goes into
    /// a junction like into any folder, but knows other links as such.
    fn is_no_file(&self) -> bool {
        self.xy.ends_with('D') || self.folder_mode == SUBMODULE
    }
}

#[derive(Default)]
struct Status<'a> {
    tracked: HashMap<&'a str, Tracked<'a>>,
    untracked: HashSet<&'a str>,
}

impl<'a> Status<'a> {
    /// The format is described in [`status`](crate::ops::status).
    fn parse(text: &'a str) -> Self {
        let mut status = Self::default();
        for record in text.split('\0') {
            let fields: Vec<&str> = record.splitn(9, ' ').collect();
            match fields[..] {
                ["1", xy, _, _, index_mode, folder_mode, _, _, path] => {
                    status.tracked.insert(path, Tracked { xy, index_mode, folder_mode });
                }
                // Its flags have other meanings. Git refuses to restore it.
                ["u", .., rest] => {
                    let path = rest.splitn(3, ' ').last().unwrap_or(rest);
                    status.tracked.insert(path, Tracked { xy: "UU", index_mode: "", folder_mode: "" });
                }
                _ => {
                    // A name that ends with a slash is a repository.
                    if let Some(path) = record.strip_prefix("? ").filter(|path| !path.ends_with('/')) {
                        status.untracked.insert(path);
                    }
                }
            }
        }
        status
    }
}

/// The folder of the repository, and which files in it will be deleted.
struct Folder<'a> {
    repo: &'a Path,
    going: HashSet<&'a str>,
    going_in_lowercase: HashSet<String>,
    /// By folder: what `obstacle` found.
    known: HashMap<String, Option<String>>,
}

impl Folder<'_> {
    /// The link or the file among the folders that lead to `path`.
    fn obstacle(&mut self, path: &str) -> Option<String> {
        let folder = &path[..path.rfind('/')?];
        if let Some(known) = self.known.get(folder) {
            return known.clone();
        }
        let found = self.obstacle(folder).or_else(|| {
            let meta = std::fs::symlink_metadata(self.repo.join(folder)).ok()?;
            (!meta.is_dir()).then(|| folder.to_string())
        });
        self.known.insert(folder.to_string(), found.clone());
        found
    }

    /// Whether a file goes that has the same name but for its case. To Windows
    /// it is the same file.
    fn goes_in_another_case(&self, path: &str) -> bool {
        self.going_in_lowercase.contains(&path.to_lowercase())
    }

    fn is_link(&self, path: &str) -> bool {
        // On Windows, junctions count. Files that are only in the cloud do not.
        std::fs::symlink_metadata(self.repo.join(path)).is_ok_and(|meta| meta.is_symlink())
    }

    fn behind_link(&mut self, path: &str) -> Result<(), GitError> {
        match self.obstacle(path) {
            Some(thing) if self.is_link(&thing) && !self.going.contains(&*thing) => {
                Err(GitError::InvalidArg(format!("{path} lies behind the link {thing}")))
            }
            _ => Ok(()),
        }
    }

    /// The first file in a folder that stays there. Folders alone do not count,
    /// and a folder that cannot be read does.
    fn file_in(&self, folder: &str) -> Option<String> {
        let Ok(entries) = std::fs::read_dir(self.repo.join(folder)) else { return Some(folder.to_string()) };
        entries.into_iter().find_map(|entry| {
            let Ok(entry) = entry else { return Some(folder.to_string()) };
            let path = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                self.file_in(&path)
            } else {
                (!self.going.contains(&*path)).then_some(path)
            }
        })
    }

    /// Fails when git would delete something else to bring this file back.
    fn check(&mut self, path: &str, file: &Tracked) -> Result<(), GitError> {
        self.behind_link(path)?;
        let stops = |what: String| Err(GitError::InvalidArg(format!("{what}: move it away first")));
        if let Some(thing) = self.obstacle(path).filter(|thing| !self.going.contains(&**thing)) {
            return stops(format!("{thing} is in the way of {path}"));
        }
        let Ok(meta) = std::fs::symlink_metadata(self.repo.join(path)) else { return Ok(()) };
        if file.index_mode == SUBMODULE {
            return Ok(()); // it is a folder, and git leaves what is in it
        }
        if meta.is_symlink() && file.is_no_file() {
            return stops(format!("the link {path} is in the way"));
        }
        // The disk knows it under a name that git does not take for the same.
        if meta.is_file() && file.is_no_file() && !self.goes_in_another_case(path) {
            return stops(format!("{path} is there in another case"));
        }
        match meta.is_dir().then(|| self.file_in(path)).flatten() {
            Some(found) => stops(match format!("{found}/").split_once("/.git/") {
                Some((repository, _)) => format!("the repository {repository} is in the way"),
                None => format!("{found} is in the way of {path}"),
            }),
            None => Ok(()),
        }
    }
}

/// Deletes a file or a link, never a folder with something in it.
fn delete(file: &Path) -> std::io::Result<()> {
    let result = match std::fs::symlink_metadata(file) {
        // Windows removes a link to a folder like an empty folder.
        Ok(meta) if meta.is_symlink() => std::fs::remove_file(file).or_else(|_| std::fs::remove_dir(file)),
        Ok(_) => std::fs::remove_file(file),
        Err(error) => Err(error),
    };
    result.or_else(|error| if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
}

/// Throws away unstaged work: tracked files go back to what is staged (or
/// committed); untracked files are deleted, and those that `git add -N` has
/// only announced, for which the index has the name and nothing to go back to.
/// Staged changes stay, and so does everything that is not named here. What
/// the status does not show any more has changed since and is left out.
pub async fn discard(
    exec: &GitExecutor,
    repo: &Path,
    tracked: &[String],
    untracked: &[String],
) -> Result<(), GitError> {
    if tracked.is_empty() && untracked.is_empty() {
        return Ok(());
    }
    // Without renames, both names of a renamed file count on their own.
    let files = if untracked.is_empty() { "--untracked-files=no" } else { "--untracked-files=all" };
    let status = exec.run_ok(repo, &["status", "--porcelain=v2", "-z", "--no-renames", files]).await?;
    let status = Status::parse(&status.stdout);
    let changed: Vec<(&str, &Tracked)> = tracked
        .iter()
        .filter_map(|path| Some((path.as_str(), status.tracked.get(path.as_str())?)))
        .filter(|(_, file)| !file.xy.ends_with('.'))
        .collect();
    // An announced file that is missing looks like an empty file of the last
    // commit. Only there it is new. This lists it like one that is staged,
    // which the status tells apart; before the first commit it fails, and all
    // of them are new.
    let mut new = None;
    if changed.iter().any(|(_, file)| file.xy == ".D") {
        let args = ["diff-index", "--cached", "--no-renames", "--diff-filter=A", "--name-only", "-z", "HEAD"];
        let run = exec.run(repo, &args).await?;
        if run.code == Some(0) {
            new = Some(run.stdout);
        }
    }
    let new: Option<HashSet<&str>> = new.as_ref().map(|new| new.split('\0').collect());
    let (announced, changed): (Vec<_>, Vec<_>) =
        changed.into_iter().partition(|(path, file)| match file.xy {
            "DD" => true,
            ".D" => new.as_ref().is_none_or(|new| new.contains(path)),
            xy => xy.ends_with('A'),
        });

    // A repository can be announced too, and stays like an untracked one.
    let has_file = |file: &Tracked| file.xy.ends_with('A') && file.folder_mode != SUBMODULE;
    let mut going: Vec<&str> =
        announced.iter().filter(|(_, file)| has_file(file)).map(|(path, _)| *path).collect();
    going.extend(untracked.iter().map(String::as_str).filter(|path| status.untracked.contains(path)));
    let mut folder = Folder {
        repo,
        going: going.iter().copied().collect(),
        going_in_lowercase: going.iter().map(|path| path.to_lowercase()).collect(),
        known: HashMap::new(),
    };
    for path in &going {
        folder.behind_link(path)?;
    }
    // Those whose place is taken wait until it is free.
    let (mut first, mut last) = (Vec::new(), Vec::new());
    for (path, file) in changed {
        folder.check(path, file)?;
        let is_taken = file.is_no_file() && std::fs::symlink_metadata(repo.join(path)).is_ok();
        let waits = is_taken || folder.obstacle(path).is_some() || folder.goes_in_another_case(path);
        if waits { &mut last } else { &mut first }.push(path.to_string());
    }

    if !first.is_empty() {
        run_on_paths(exec, repo, &["restore", "--worktree"], &first).await?;
    }
    if !announced.is_empty() || !last.is_empty() {
        // Writes the index in any case: when it is locked, this fails before
        // something is deleted.
        let args = ["update-index", "--force-write-index", "--force-remove", "-z", "--stdin"];
        let names: String = announced.iter().map(|(path, _)| format!("{path}\0")).collect();
        let run = exec.run_with_stdin(repo, &args, names.as_bytes()).await?;
        if run.code != Some(0) {
            return Err(GitError::Failed { code: run.code, stderr: run.stderr });
        }
    }
    let files: Vec<(String, PathBuf)> =
        going.iter().map(|path| (path.to_string(), repo.join(path))).collect();
    let deleted = tokio::task::spawn_blocking(move || {
        files.iter().try_for_each(|(path, file)| {
            delete(file).map_err(|error| std::io::Error::new(error.kind(), format!("{path}: {error}")))
        })
    });
    deleted.await.map_err(std::io::Error::from).flatten().map_err(GitError::Io)?;
    if !last.is_empty() {
        run_on_paths(exec, repo, &["restore", "--worktree"], &last).await?;
    }
    Ok(())
}
