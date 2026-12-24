//! Minimal commit log via CLI. The gix-backed streaming feed
//! replaces this for the graph view in Phase 1. Fails on empty repos
//! (no commits yet) — callers should treat that as "no history".

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

/// Field/record separators chosen so no git field can contain them:
/// `%x1f` unit separator, `%x1e` record separator. `--pretty=format:` (not
/// `--format=`) is used because the latter appends a newline after every
/// record, which would corrupt the first field of each record but one.
const FORMAT: &str = "--pretty=format:%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1e";

/// What this app reads, whatever the user set for Git. What Git cannot turn
/// into it is read lossily: one such commit must not hide the rest.
const UTF8: &str = "--encoding=UTF-8";

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub oid: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    pub author_time: i64,
    pub subject: String,
}

pub fn parse_log(output: &str) -> Vec<LogEntry> {
    output
        .split('\x1e')
        .map(str::trim) // records may carry stray newlines (see FORMAT comment)
        .filter(|rec| !rec.is_empty())
        .filter_map(|rec| {
            let f: Vec<&str> = rec.split('\x1f').collect();
            if f.len() < 6 {
                return None;
            }
            Some(LogEntry {
                oid: f[0].to_string(),
                parents: if f[1].is_empty() { vec![] } else { f[1].split(' ').map(String::from).collect() },
                author_name: f[2].to_string(),
                author_email: f[3].to_string(),
                author_time: f[4].parse().unwrap_or(0),
                subject: f[5].to_string(),
            })
        })
        .collect()
}

pub async fn log(exec: &GitExecutor, repo: &Path, limit: Option<usize>) -> Result<Vec<LogEntry>, GitError> {
    let max_count = limit.map(|n| format!("--max-count={n}"));
    let mut args: Vec<&str> = vec!["log", UTF8, FORMAT];
    if let Some(m) = max_count.as_deref() {
        args.push(m);
    }
    let run = exec.run_ok_lossy(repo, &args).await?;
    Ok(parse_log(&run.stdout))
}

/// A commit of a branch, as its pull request would describe it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitText {
    pub subject: String,
    pub body: String,
}

/// The commits `head` has and `base` does not, newest first, without merges.
pub async fn commits_between(
    exec: &GitExecutor,
    repo: &Path,
    base: &str,
    head: &str,
    limit: usize,
) -> Result<Vec<CommitText>, GitError> {
    if base.starts_with('-') || base.is_empty() || head.is_empty() {
        return Err(GitError::InvalidArg("invalid revision".into()));
    }
    let (max, range) = (format!("--max-count={limit}"), format!("{base}..{head}"));
    let run = exec
        .run_ok_lossy(repo, &["log", UTF8, "--no-merges", "--pretty=format:%s%x1f%b%x1e", &max, &range, "--"])
        .await?;
    Ok(run
        .stdout
        .split('\x1e')
        .filter_map(|record| record.split_once('\x1f'))
        .map(|(subject, body)| CommitText { subject: subject.trim().into(), body: body.trim().into() })
        .collect())
}

/// How many commits `head` has and `base` does not, merges included: a branch
/// of only merges still has something to offer.
pub async fn count_between(
    exec: &GitExecutor,
    repo: &Path,
    base: &str,
    head: &str,
) -> Result<usize, GitError> {
    if base.starts_with('-') || base.is_empty() || head.is_empty() {
        return Err(GitError::InvalidArg("invalid revision".into()));
    }
    let run = exec.run_ok(repo, &["rev-list", "--count", &format!("{base}..{head}"), "--"]).await?;
    Ok(run.stdout.trim().parse().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records() {
        let out = "aaa\x1f\x1fTest User\x1ft@example.com\x1f1700000000\x1ffirst\x1eaaa\x1fbbb\x1fTest User\x1ft@example.com\x1f1700000100\x1fsecond\x1e";
        let entries = parse_log(out);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].subject, "first");
        assert!(entries[0].parents.is_empty());
        assert_eq!(entries[1].parents, vec!["bbb".to_string()]);
        assert_eq!(entries[1].author_time, 1700000100);
    }
}
