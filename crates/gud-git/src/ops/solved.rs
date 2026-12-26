//! Files that were in conflict and are solved: Git remembers the versions of a
//! conflict in its index when somebody stages a solution, whoever that is. So
//! what was solved in a terminal is known too, and every conflict can be made
//! again.

use std::collections::HashMap;
use std::path::Path;

use crate::executor::{GitError, GitExecutor, GitRun};
use crate::ops::conflicts::{conflict_files, keep_modes, sides_in, Sides, Stages, MODULE};
use crate::ops::ending::{forget, metadata, read_file};
use crate::ops::kept::{keep, Precious, Stored, MOST_OF_ONE};

/// The versions of the conflict that a file was in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SolvedFile {
    pub path: String,
    pub stages: Stages,
}

struct Solved {
    sides: Sides,
    /// Mode and object of what is staged. `None` when that is that it is gone.
    staged: Option<(String, String)>,
}

/// Those that are solved and in no commit yet, in the order of their names.
pub async fn solved_files(exec: &GitExecutor, repo: &Path) -> Result<Vec<SolvedFile>, GitError> {
    let mut all: Vec<_> = solved(exec, repo, None)
        .await?
        .into_iter()
        .map(|(path, solved)| SolvedFile { path, stages: solved.sides.stages() })
        .collect();
    all.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(all)
}

async fn solved(
    exec: &GitExecutor,
    repo: &Path,
    only: Option<&str>,
) -> Result<HashMap<String, Solved>, GitError> {
    let list = async |what: &str| {
        let mut args = vec!["--literal-pathspecs", "ls-files", what, "-z", "--"];
        args.extend(only);
        Ok(exec.run_ok_lossy(repo, &args).await?.stdout)
    };
    let mut all = sides_in(&list("--resolve-undo").await?);
    if all.is_empty() {
        return Ok(HashMap::new());
    }
    let (in_conflict, staged) = tokio::try_join!(list("-u"), list("-s"))?;
    // Git still remembers it when the file is in conflict again.
    sides_in(&in_conflict).into_keys().for_each(|path| drop(all.remove(&path)));
    let mut all: HashMap<_, _> =
        all.into_iter().map(|(path, sides)| (path, Solved { sides, staged: None })).collect();
    for record in staged.split('\0') {
        let Some((about, path)) = record.split_once('\t') else { continue };
        let Some(solved) = all.get_mut(path) else { continue };
        let mut words = about.split(' ').map(str::to_owned);
        solved.staged = words.next().zip(words.next());
    }
    // It remembers it after a commit too. Then the last commit has what is staged,
    // which it also has when ours was taken.
    let changed = match exec.run_lossy(repo, &["diff-index", "--cached", "-z", "--name-only", "HEAD"]).await?
    {
        run if run.code == Some(0) => run.stdout,
        // Before the first commit there is nothing it could be in.
        _ => return Ok(all),
    };
    let changed: std::collections::HashSet<_> = changed.split('\0').collect();
    all.retain(|path, solved| changed.contains(&**path) || solved.staged == solved.sides.0[1]);
    Ok(all)
}

/// Why a file was not marked as solved with the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// It is in another conflict than the one that was seen, or in none.
    OtherConflict,
    HasMarkers,
    /// Another program has it open, for example.
    Unreadable,
    /// Somebody has to say which version is right, and nobody has.
    Choose,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marked {
    pub done: Vec<String>,
    pub left: Vec<(String, Reason)>,
}

/// Stages what somebody has solved of these files, all at once. Nothing is
/// written into a file.
pub async fn mark_solved(
    exec: &GitExecutor,
    repo: &Path,
    seen: &[(String, Stages)],
) -> Result<Marked, GitError> {
    let list = exec.run_ok_lossy(repo, &["ls-files", "-u", "-z"]).await?.stdout;
    let sides = sides_in(&list);
    let now: HashMap<_, _> =
        conflict_files(exec, repo).await?.into_iter().map(|file| (file.path.clone(), file)).collect();
    let mut all: Vec<(&str, Result<&Sides, Reason>)> = Vec::new();
    for (path, stages) in seen {
        let is_file = |(mode, _): &(String, String)| mode.starts_with("100");
        let answer = match (now.get(path), sides.get(path)) {
            (Some(file), Some(sides)) if file.stages == *stages && sides.stages() == *stages => {
                if file.error.is_some() {
                    Err(Reason::Unreadable)
                } else if file.has_markers {
                    Err(Reason::HasMarkers)
                } else if !(sides.0[1].as_ref().is_some_and(is_file)
                    && sides.0[2].as_ref().is_some_and(is_file)
                    && (file.binary || file.worktree.is_some()))
                {
                    Err(Reason::Choose)
                } else {
                    Ok(sides)
                }
            }
            _ => Err(Reason::OtherConflict),
        };
        all.push((path, answer));
    }

    // What Git cannot merge, such as a picture, it leaves as ours has it.
    let (asked, ours): (Vec<_>, Vec<_>) = all
        .iter()
        .filter_map(|(path, answer)| Some((*path, answer.ok()?.0[1].as_ref()?.1.clone())))
        .filter(|(path, _)| !path.contains('\n'))
        .unzip();
    let input = asked.iter().map(|path| format!("{path}\n")).collect::<String>();
    let hashes = match asked.is_empty() {
        true => String::new(),
        false => {
            succeeded(exec.run_with_stdin(repo, &["hash-object", "--stdin-paths"], input.as_bytes()).await?)?
                .stdout
        }
    };
    let touched: std::collections::HashSet<_> = asked
        .iter()
        .zip(hashes.lines().zip(&ours))
        .filter(|(_, (is, was))| is != was)
        .map(|(at, _)| *at)
        .collect();
    let mut marked = Marked::default();
    let mut modes = Vec::new();
    for (path, answer) in &all {
        match answer {
            Ok(sides) if touched.contains(path) => {
                marked.done.push((*path).to_owned());
                modes.extend(sides.mode().map(|mode| (*path, mode)));
            }
            Ok(_) => marked.left.push(((*path).to_owned(), Reason::Choose)),
            Err(reason) => marked.left.push(((*path).to_owned(), *reason)),
        }
    }
    if marked.done.is_empty() {
        return Ok(marked);
    }
    let input = marked.done.join("\0");
    let add = async |sparse: &[&str]| {
        let args = [
            &["--literal-pathspecs", "add", "-A"],
            sparse,
            &["--pathspec-from-file=-", "--pathspec-file-nul"],
        ]
        .concat();
        exec.run_with_stdin(repo, &args, input.as_bytes()).await
    };
    let mut run = add(&["--sparse"]).await?;
    if run.code == Some(129) {
        // Before 2.34, Git does not know the option.
        run = add(&[]).await?;
    }
    succeeded(run)?;
    keep_modes(exec, repo, &modes).await?;
    Ok(marked)
}

fn succeeded(run: GitRun) -> Result<GitRun, GitError> {
    match run.code {
        Some(0) => Ok(run),
        code => Err(GitError::Failed { code, stderr: run.stderr }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undone {
    /// With the id of the copy of what was there, see [`kept`](super::kept). There
    /// is none when it was only one of the sides.
    Done { kept: Option<String> },
    /// Nothing was done: the file is too large for a copy.
    WouldLose,
}

/// Makes the conflict with these versions again, as Git left it. What was there
/// is kept before, and only `even_if_lost` lets it go without.
pub async fn undo_solved(
    exec: &GitExecutor,
    repo: &Path,
    path: &str,
    expected: &Stages,
    even_if_lost: bool,
) -> Result<Undone, GitError> {
    let solved = solved(exec, repo, Some(path)).await?.remove(path);
    let solved = solved.filter(|solved| solved.sides.stages() == *expected).ok_or(GitError::OtherConflict)?;
    let sides = &solved.sides;
    let is_module = |side: &(String, String)| side.0 == MODULE;
    let has_module = sides.0.iter().chain([&solved.staged]).flatten().any(is_module);

    // In a submodule nothing is touched.
    let mut what = Precious { stored: Vec::new(), files: Vec::new(), commits: Vec::new() };
    if !has_module {
        let there = metadata(repo, path.as_bytes())?.filter(|metadata| !metadata.is_dir());
        let is_side = sides.0.contains(&solved.staged);
        let is_staged = match (&there, &solved.staged) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(_), Some(_)) => {
                let args = ["--literal-pathspecs", "diff", "--no-ext-diff", "--quiet", "--", path];
                exec.run_lossy(repo, &args).await?.code == Some(0)
            }
        };
        if let Some((mode, oid)) = solved.staged.as_ref().filter(|_| !is_side) {
            let (mode, oid) = (mode.clone(), oid.clone());
            what.stored.push(Stored { part: "index", path: path.into(), mode, oid });
        }
        if let Some(there) = there.filter(|_| !is_side || !is_staged) {
            if there.len() <= MOST_OF_ONE {
                let file = read_file(repo, path.as_bytes())?;
                what.files.extend(file.map(|(mode, content)| (path.into(), mode, content)));
            } else if !is_staged && !even_if_lost {
                return Ok(Undone::WouldLose);
            }
        }
    }
    let kept = match what.stored.is_empty() && what.files.is_empty() {
        true => None,
        false => Some(keep(exec, repo, "undo", None, &what).await?),
    };
    // Whoever writes into it right now does so for a reason.
    if let Some((_, _, content)) = what.files.first() {
        if !read_file(repo, path.as_bytes())?.is_some_and(|(_, now)| now == *content) {
            forget(exec, repo, kept).await;
            return Err(GitError::InvalidArg(format!("{path} has just changed: nothing was done")));
        }
    }
    again(exec, repo, path, sides).await?;
    Ok(Undone::Done { kept })
}

async fn again(exec: &GitExecutor, repo: &Path, path: &str, sides: &Sides) -> Result<(), GitError> {
    let is_file =
        |side: &Option<(String, String)>| side.as_ref().is_some_and(|(mode, _)| mode.starts_with("100"));
    let [_, ours, theirs] = &sides.0;
    if is_file(ours) && is_file(theirs) {
        exec.run_ok(repo, &["--literal-pathspecs", "checkout", "--merge", "--", path]).await?;
        return Ok(());
    }
    // Git merges nothing else. The versions are put back by hand, and the folder
    // gets the one that Git leaves there.
    let nothing = "0".repeat(sides.0.iter().flatten().next().map_or(40, |(_, oid)| oid.len()));
    let mut entries = format!("0 {nothing}\t{path}\0");
    for (stage, side) in (1..).zip(&sides.0) {
        if let Some((mode, oid)) = side {
            entries.push_str(&format!("{mode} {oid} {stage}\t{path}\0"));
        }
    }
    let run = exec.run_with_stdin(repo, &["update-index", "-z", "--index-info"], entries.as_bytes()).await?;
    succeeded(run)?;
    let side = match (ours, theirs) {
        (Some((mode, _)), _) if mode != MODULE => "--ours",
        (None, Some((mode, _))) if mode != MODULE => "--theirs",
        _ => return Ok(()),
    };
    exec.run_ok(repo, &["--literal-pathspecs", "checkout", side, "--", path]).await?;
    Ok(())
}
