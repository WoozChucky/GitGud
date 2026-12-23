//! `git status --porcelain=v2 -z --branch` parsing + status API.
//!
//! Wire format verified against git 2.56 (golden fixtures below). Records
//! are NUL-terminated, never newline-terminated:
//! - headers: `# branch.oid <oid>`, `# branch.head <name>`, `# branch.upstream <up>`,
//!   `# branch.ab +N -N` (empty value = unset; `(detached)` = detached HEAD)
//! - `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
//! - `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X<score>> <path>\0<origPath>`
//! - `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>` (per git docs)
//! - `? <path>` untracked, `! <path>` ignored

use std::path::Path;

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum StatusEntry {
    Untracked {
        path: String,
    },
    Ignored {
        path: String,
    },
    /// Tracked change; `xy` are the porcelain v2 index/worktree flags
    /// (e.g. `M.`, `.M`, `A.`, `D `, `MM`, `R.`...).
    Modified {
        xy: String,
        path: String,
    },
    Renamed {
        xy: String,
        score: String,
        path: String,
        orig_path: String,
    },
    /// Unmerged/conflicted; `xy` is one of DD AA UU AU UA DU UD.
    Conflicted {
        xy: String,
        path: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatusReport {
    pub head_oid: Option<String>,
    /// None = detached HEAD or unborn branch.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: i32,
    pub behind: i32,
    pub entries: Vec<StatusEntry>,
}

impl StatusReport {
    pub fn is_detached(&self) -> bool {
        self.head_oid.is_some() && self.branch.is_none()
    }

    /// Clean = no entries other than ignored files.
    pub fn is_clean(&self) -> bool {
        self.entries.iter().all(|e| matches!(e, StatusEntry::Ignored { .. }))
    }
}

/// Run `git status` and parse the porcelain v2 -z output.
pub async fn status(exec: &GitExecutor, repo: &Path) -> Result<StatusReport, GitError> {
    // Enumerate individual untracked files, even when Git's configuration
    // would otherwise collapse directories or hide untracked entries.
    let run =
        exec.run_ok(repo, &["status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"]).await?;
    Ok(parse_porcelain_v2(&run.stdout))
}

pub fn parse_porcelain_v2(s: &str) -> StatusReport {
    let segments: Vec<&str> = s.split('\0').collect();
    let mut rep = StatusReport::default();
    let mut i = 0;
    while i < segments.len() {
        let rec = segments[i];
        i += 1;
        if rec.is_empty() {
            continue;
        }
        match rec.as_bytes()[0] {
            b'#' => parse_header(rec, &mut rep),
            b'?' => rep.entries.push(StatusEntry::Untracked { path: rec[2..].to_string() }),
            b'!' => rep.entries.push(StatusEntry::Ignored { path: rec[2..].to_string() }),
            b'1' => {
                // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
                let f: Vec<&str> = rec.splitn(9, ' ').collect();
                if f.len() >= 9 {
                    rep.entries.push(StatusEntry::Modified { xy: f[1].to_string(), path: f[8].to_string() });
                }
            }
            b'2' => {
                // 2 <XY> ... <score> <path>\0<origPath>  (origPath = next segment)
                let f: Vec<&str> = rec.splitn(10, ' ').collect();
                if f.len() >= 10 && i < segments.len() {
                    let orig = segments[i];
                    i += 1;
                    rep.entries.push(StatusEntry::Renamed {
                        xy: f[1].to_string(),
                        score: f[8].to_string(),
                        path: f[9].to_string(),
                        orig_path: orig.to_string(),
                    });
                }
            }
            b'u' => {
                // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
                let f: Vec<&str> = rec.splitn(11, ' ').collect();
                if f.len() >= 11 {
                    rep.entries
                        .push(StatusEntry::Conflicted { xy: f[1].to_string(), path: f[10].to_string() });
                }
            }
            _ => {} // unknown record type: skip defensively
        }
    }
    rep
}

fn parse_header(rec: &str, rep: &mut StatusReport) {
    let rest = rec.strip_prefix("# ").unwrap_or(rec);
    let (key, val) = rest.split_once(' ').unwrap_or((rest, ""));
    match key {
        "branch.oid" => {
            if !val.is_empty() && val != "(unknown)" {
                rep.head_oid = Some(val.to_string());
            }
        }
        "branch.head" => {
            if !val.is_empty() && val != "(detached)" {
                rep.branch = Some(val.to_string());
            }
        }
        "branch.upstream" => {
            if !val.is_empty() {
                rep.upstream = Some(val.to_string());
            }
        }
        "branch.ab" => {
            let mut f = val.split_whitespace();
            rep.ahead = f.next().and_then(|v| v.trim_start_matches('+').parse().ok()).unwrap_or(0);
            rep.behind = f.next().and_then(|v| v.trim_start_matches('-').parse().ok()).unwrap_or(0);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Golden captures from git 2.56 (2026-12-21).

    #[test]
    fn parses_rename_record() {
        let s = "# branch.oid 75e2debad43a8ade0cff6c0b923ea234e64ffcbd\u{0}# branch.head main\u{0}2 R. N... 100644 100644 100644 c1b0730e0133447badcfd47fd144e254807b06e1 c1b0730e0133447badcfd47fd144e254807b06e1 R100 beta.txt\u{0}alpha.txt\u{0}";
        let rep = parse_porcelain_v2(s);
        assert_eq!(rep.head_oid.as_deref(), Some("75e2debad43a8ade0cff6c0b923ea234e64ffcbd"));
        assert_eq!(rep.branch.as_deref(), Some("main"));
        assert_eq!(rep.entries.len(), 1);
        match &rep.entries[0] {
            StatusEntry::Renamed { xy, score, path, orig_path } => {
                assert_eq!(xy, "R.");
                assert_eq!(score, "R100");
                assert_eq!(path, "beta.txt");
                assert_eq!(orig_path, "alpha.txt");
            }
            other => panic!("expected rename, got {other:?}"),
        }
    }

    #[test]
    fn parses_added_and_untracked() {
        let s = "# branch.oid 75e2debad43a8ade0cff6c0b923ea234e64ffcbd\u{0}# branch.head main\u{0}1 A. N... 000000 100644 100644 0000000000000000000000000000000000000000 f3c6c3c68af484bd95bc7b7a38276c6c014d6aa3 untracked.txt\u{0}? alpha.txt\u{0}";
        let rep = parse_porcelain_v2(s);
        assert_eq!(rep.entries.len(), 2);
        assert!(
            matches!(&rep.entries[0], StatusEntry::Modified { xy, path } if xy == "A." && path == "untracked.txt")
        );
        assert!(matches!(&rep.entries[1], StatusEntry::Untracked { path } if path == "alpha.txt"));
    }

    #[test]
    fn parses_upstream_and_ahead_behind() {
        let s = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0";
        let rep = parse_porcelain_v2(s);
        assert_eq!(rep.upstream.as_deref(), Some("origin/main"));
        assert_eq!(rep.ahead, 2);
        assert_eq!(rep.behind, 1);
    }

    #[test]
    fn detached_head_has_no_branch() {
        let s = "# branch.oid abc123\0# branch.head (detached)\0";
        let rep = parse_porcelain_v2(s);
        assert_eq!(rep.branch, None);
        assert!(rep.is_detached());
    }

    #[test]
    fn conflict_record_per_docs() {
        let s = "# branch.head main\0u UU N... 100644 100644 100644 100644 aaaa bbbb cccc both.txt\0";
        let rep = parse_porcelain_v2(s);
        assert_eq!(rep.entries.len(), 1);
        assert!(
            matches!(&rep.entries[0], StatusEntry::Conflicted { xy, path } if xy == "UU" && path == "both.txt")
        );
    }

    #[test]
    fn clean_report() {
        let rep = parse_porcelain_v2("# branch.oid abc\0# branch.head main\0");
        assert!(rep.is_clean());
        assert_eq!(rep.branch.as_deref(), Some("main"));
    }
}
