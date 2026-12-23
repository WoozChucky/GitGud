use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;
use walkdir::WalkDir;

/// Directories never worth descending into during discovery.
const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    "vendor",
    ".cache",
    ".vs",
    "AppData",
    "$RECYCLE.BIN",
    "System Volume Information",
    "Program Files",
    "Program Files (x86)",
    "Windows",
];

#[derive(Debug, Clone, Serialize)]
pub struct RepoInfo {
    pub path: PathBuf,
    pub name: String,
}

/// Scan each root for repositories (dirs containing `.git`) up to `max_depth`.
/// Results sorted by name (case-insensitive), deduplicated by path.
pub fn discover(roots: &[PathBuf], max_depth: usize) -> Vec<RepoInfo> {
    let mut out = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        for entry in
            WalkDir::new(root).max_depth(max_depth).follow_links(false).into_iter().filter_entry(|e| {
                !e.file_type().is_dir()
                    || !IGNORED_DIRS.contains(&&e.file_name().to_string_lossy().into_owned()[..])
            })
        {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            if entry.file_type().is_dir() && entry.path().join(".git").exists() {
                let path = entry.path().to_path_buf();
                if seen.insert(path.clone()) {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    out.push(RepoInfo { path, name });
                }
            }
        }
    }
    out.sort_by_key(|r| r.name.to_lowercase());
    out
}

/// Looks for repositories without being told where: next to the ones already
/// known (two levels, `src/<repo>` and `src/<owner>/<repo>`), plus explicit
/// `roots`. A repository directly in the home folder or on a drive root says
/// little about where the others are, so those are only looked at one level
/// deep instead of walking half the disk.
pub fn discover_near(
    roots: &[PathBuf],
    max_depth: usize,
    known: &[PathBuf],
    home: Option<&Path>,
) -> Vec<RepoInfo> {
    let mut parents: Vec<PathBuf> =
        known.iter().filter_map(|repo| repo.parent()).map(Path::to_path_buf).collect();
    parents.sort();
    parents.dedup();
    let (shallow, near): (Vec<_>, Vec<_>) =
        parents.into_iter().partition(|dir| dir.parent().is_none() || Some(dir.as_path()) == home);
    let mut out = discover(roots, max_depth);
    out.extend(discover(&near, 2));
    out.extend(discover(&shallow, 1));
    let mut seen = HashSet::new();
    out.retain(|repo| seen.insert(repo.path.clone()));
    out.sort_by_key(|repo| repo.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("gitgud-test-{}-{}", tag, std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn finds_repos_and_skips_ignored() {
        let root = temp_root("discover");
        std::fs::create_dir_all(root.join("proj-a/.git")).unwrap();
        std::fs::create_dir_all(root.join("proj-b")).unwrap(); // not a repo
        std::fs::create_dir_all(root.join("node_modules/dep-x/.git")).unwrap(); // ignored
        std::fs::create_dir_all(root.join("deep/nested/proj-c/.git")).unwrap();

        let repos = discover(std::slice::from_ref(&root), 4);
        let names: Vec<_> = repos.iter().map(|r| r.name.as_str()).collect();
        assert!(names.contains(&"proj-a"));
        assert!(names.contains(&"proj-c"));
        assert!(!names.contains(&"dep-x"));
        assert!(!names.contains(&"proj-b"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn depth_limit_respected() {
        let root = temp_root("depth");
        std::fs::create_dir_all(root.join("a/b/c/d/e/proj/.git")).unwrap();
        let shallow = discover(std::slice::from_ref(&root), 2);
        let deep = discover(std::slice::from_ref(&root), 6);
        assert!(shallow.is_empty());
        assert_eq!(deep.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn finds_the_neighbours_of_known_repositories() {
        let root = temp_root("near");
        for repo in ["src/a/.git", "src/b/.git", "src/owner/c/.git", "loose/.git", "deep/one/d/.git"] {
            std::fs::create_dir_all(root.join(repo)).unwrap();
        }
        let names = |repos: Vec<RepoInfo>| repos.into_iter().map(|r| r.name).collect::<Vec<_>>();
        // `loose` sits in the home folder: only its direct neighbours count.
        let known = [root.join("src/a"), root.join("loose")];
        assert_eq!(names(discover_near(&[], 4, &known, Some(&root))), ["a", "b", "c", "loose"]);
        assert!(discover_near(&[], 4, &[], None).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }
}
