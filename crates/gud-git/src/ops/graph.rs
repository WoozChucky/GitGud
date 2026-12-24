//! Commit graph feed: ref decoration + HEAD info laid out with [`gud_graph`].
//!
//! Backend adapter seam (Phase 6 part 6l): [`GraphSource`] is the
//! data-source contract; [`CliGraphSource`] (git text protocol) is the
//! shipped implementation. A gitoxide backend can be added later behind the
//! same trait. All backends assemble through
//! [`build_feed`], so identical feed data yields byte-identical output.

use std::collections::HashMap;
use std::path::Path;

use async_trait::async_trait;
use serde::Serialize;

use crate::executor::{GitError, GitExecutor};
use crate::ops::log::{parse_log, LogEntry};

/// A ref pointing at a commit.
#[derive(Debug, Clone, Serialize)]
pub struct RefInfo {
    /// Short name: `main`, `v1.2.0` (prefix stripped).
    pub name: String,
    /// `branch` or `tag`.
    pub kind: String,
}

/// One rendered graph row.
#[derive(Debug, Clone, Serialize)]
pub struct GraphRow {
    pub oid: String,
    /// Lane column (0 = first-parent spine).
    pub lane: u32,
    /// Parent oids (order preserved).
    pub parents: Vec<String>,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
    /// Unix seconds.
    pub author_time: i64,
    pub refs: Vec<RefInfo>,
    pub is_head: bool,
}

/// One drawable edge (parent → child), lane-resolved. A `from_oid` without a
/// row is a parent beyond the loaded commits: the line runs off the bottom.
#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub from_oid: String,
    pub from_lane: u32,
    pub to_oid: String,
    pub to_lane: u32,
    /// The lane the line runs down between the two rows.
    pub lane: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphFeed {
    /// Branch name; None = detached HEAD.
    pub head_branch: Option<String>,
    pub head_oid: Option<String>,
    /// Newest first.
    pub rows: Vec<GraphRow>,
    pub edges: Vec<GraphEdge>,
}

/// Field/record separators (same scheme as the log op): unit separator +
/// record separator. NOTE: `git log` interprets `%xHH` escapes, but
/// `for-each-ref` does NOT — its formats must embed the real control bytes
/// (Rust `\x1f`/`\x1e` escapes below), which git passes through literally.
const LOG_FORMAT: &str = "--pretty=format:%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1e";
const REF_FORMAT: &str = "--format=%(objectname)\x1f%(*objectname)\x1f%(refname)\x1e";

/// HEAD state of a repository.
///
/// `oid == None` means unborn (no commits yet); `branch == None` means
/// detached HEAD (or unborn).
#[derive(Debug, Clone)]
pub struct HeadState {
    pub oid: Option<String>,
    pub branch: Option<String>,
}

/// One decoration ref, mapped to the commit it decorates.
///
/// `oid` is the commit oid, also for annotated tags.
#[derive(Debug, Clone)]
pub struct RawRef {
    pub oid: String,
    /// Prefix-stripped short name: `main`, `v1.2.0`, `origin/next`.
    pub name: String,
    /// `branch` or `tag`.
    pub kind: String,
}

/// Backend-agnostic graph-feed input: everything [`build_feed`] needs.
#[derive(Debug, Clone)]
pub struct FeedData {
    pub head: HeadState,
    pub refs: Vec<RawRef>,
    pub entries: Vec<LogEntry>,
}

/// Graph-feed data source — the backend adapter seam. Same
/// contract shape as the hosting providers' `HostingAdapter`: one trait, one
/// impl per backend, callable as `Arc<dyn GraphSource>`.
///
/// [`CliGraphSource`] is the shipped backend (git text protocol through
/// [`GitExecutor`]). A gitoxide-backed source can be added later behind this
/// trait without touching [`graph`] or any caller.
#[async_trait]
pub trait GraphSource: Send + Sync {
    /// HEAD state, decoration refs and the walked commits (topological,
    /// newest first, capped by `limit`). Unborn repos yield empty `refs` and
    /// `entries` with `head.oid == None`.
    ///
    /// `exclude` names LOCAL branches to keep out of the walk (Phase 7d,
    /// the sidebar eye toggle): empty = every ref (`--all`).
    /// The head commit is always walked, so a stale-hidden or detached head
    /// never blanks the graph.
    async fn feed(&self, repo: &Path, limit: Option<usize>, exclude: &[String])
        -> Result<FeedData, GitError>;
}

/// The CLI backend: `git log --topo-order` + `for-each-ref` +
/// `rev-parse`/`symbolic-ref`.
pub struct CliGraphSource<'a> {
    exec: &'a GitExecutor,
}

impl<'a> CliGraphSource<'a> {
    pub fn new(exec: &'a GitExecutor) -> Self {
        Self { exec }
    }

    /// `git log --topo-order` over every branch and tag → walked commit entries (newest first).
    /// With a non-empty `exclude`, those are replaced by the visible local
    /// branches + `--remotes` + the head oid: hidden-branch tips leave the
    /// walk, everything else (remote refs, tags reachable from visible refs,
    /// HEAD) stays.
    async fn entries(
        &self,
        repo: &Path,
        limit: Option<usize>,
        exclude: &[String],
        head_oid: Option<&str>,
    ) -> Result<Vec<LogEntry>, GitError> {
        // The encoding is what this app reads, and signatures would stand between
        // the commits, whatever the user set for Git.
        let mut args: Vec<String> =
            ["log", "--topo-order", "--encoding=UTF-8", "--no-show-signature"].map(String::from).to_vec();
        let mut starts = None;
        if exclude.is_empty() {
            // Not `--all`: it also walks stashes and the backup refs of other
            // tools, which show up as commits nothing in the window explains.
            args.extend(["HEAD", "--branches", "--remotes", "--tags"].map(String::from));
        } else {
            // Through stdin: thousands of names do not fit a command line.
            // Full names, because `--branches=main` means `main/*`. One that
            // was deleted a moment ago is skipped instead of failing the log.
            args.extend(["--remotes", "--ignore-missing", "--stdin"].map(String::from));
            let mut lines = self.visible_branches(repo, exclude).await?;
            lines.extend(head_oid.map(String::from));
            starts = Some(lines.join("\n") + "\n");
        }
        let limit_arg;
        if let Some(n) = limit {
            limit_arg = n.to_string();
            args.push("--max-count".to_string());
            args.push(limit_arg);
        }
        args.push(LOG_FORMAT.to_string());
        // Or HEAD could also mean a file of that name.
        args.push("--".to_string());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        // Lossy: one commit in an undeclared encoding must not hide the rest.
        let run = match starts {
            Some(starts) => self.exec.run_lossy_with_stdin(repo, &refs, starts.as_bytes()).await?,
            None => self.exec.run_lossy(repo, &refs).await?,
        };
        if run.code != Some(0) {
            return Err(GitError::Failed { code: run.code, stderr: run.stderr });
        }
        Ok(parse_log(&run.stdout))
    }

    /// Full names (`refs/heads/main`) of the local branches not in `exclude`,
    /// which holds the short names Git gives them: `heads/v1` when there is a
    /// tag `v1` as well.
    async fn visible_branches(&self, repo: &Path, exclude: &[String]) -> Result<Vec<String>, GitError> {
        let format = "--format=%(refname:short) %(refname)";
        let run = self.exec.run_ok(repo, &["for-each-ref", format, "refs/heads"]).await?;
        Ok(run
            .stdout
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(short, _)| !exclude.iter().any(|hidden| hidden == short))
            .map(|(_, full)| full.to_string())
            .collect())
    }
}

#[async_trait]
impl GraphSource for CliGraphSource<'_> {
    async fn feed(
        &self,
        repo: &Path,
        limit: Option<usize>,
        exclude: &[String],
    ) -> Result<FeedData, GitError> {
        // HEAD state first: unborn branches (no commits yet) short-circuit to
        // an empty feed — `git log` fails there, but an empty repo
        // is not an error.
        let head = HeadState {
            oid: head_commit_oid(self.exec, repo).await?,
            branch: head_branch(self.exec, repo).await?,
        };
        if head.oid.is_none() {
            return Ok(FeedData { head, refs: vec![], entries: vec![] });
        }
        // Refs (cheap, independent of row limit).
        let refs = fetch_refs(self.exec, repo).await?;
        let entries = self.entries(repo, limit, exclude, head.oid.as_deref()).await?;
        Ok(FeedData { head, refs, entries })
    }
}

/// Build the graph feed for `repo`. `limit` caps rows (None = all);
/// `exclude` names local branches to keep out of the walk (empty = every ref).
///
/// Phase 1 contract, unchanged: callers always get a [`GraphFeed`]. Today
/// the only backend is the CLI one; the adapter seam for future backends is
/// [`GraphSource`].
pub async fn graph(
    exec: &GitExecutor,
    repo: &Path,
    limit: Option<usize>,
    exclude: &[String],
) -> Result<GraphFeed, GitError> {
    let source = CliGraphSource::new(exec);
    let data = source.feed(repo, limit, exclude).await?;
    Ok(build_feed(data))
}

/// Assemble lane layout, rows and edges from backend-agnostic feed data.
/// Shared by every [`GraphSource`] implementation: identical data ⇒
/// byte-identical feed, so a future backend only has to produce the data,
/// not re-derive the layout.
pub(crate) fn build_feed(data: FeedData) -> GraphFeed {
    let FeedData { head, refs, entries } = data;
    let head_oid = head.oid;
    let head_branch = head.branch;
    if entries.is_empty() {
        return GraphFeed { head_branch, head_oid, rows: vec![], edges: vec![] };
    }

    // Lane assignment on the topologically ordered list. Parent oids map to
    // row indices; parents outside the window (limit cutoff) get the indices
    // after the last row.
    let rows_by_oid: HashMap<&str, usize> =
        entries.iter().enumerate().map(|(i, e)| (e.oid.as_str(), i)).collect();
    let mut oid_index = rows_by_oid.clone();
    let mut outside: Vec<&str> = Vec::new();
    for parent in entries.iter().flat_map(|e| &e.parents) {
        oid_index.entry(parent).or_insert_with(|| {
            outside.push(parent);
            entries.len() + outside.len() - 1
        });
    }
    let gc: Vec<gud_graph::GraphCommit> = entries
        .iter()
        .map(|e| gud_graph::GraphCommit {
            parents: e.parents.iter().map(|p| oid_index[p.as_str()] as u32).collect(),
        })
        .collect();
    let spine = spine_start(&entries, &rows_by_oid, &refs, head_oid.as_deref(), head_branch.as_deref());
    let layout = gud_graph::assign_lanes(&gc, spine);

    // oid → refs map.
    let mut by_oid: HashMap<&str, Vec<RefInfo>> = HashMap::new();
    for r in &refs {
        by_oid.entry(&r.oid).or_default().push(RefInfo { name: r.name.clone(), kind: r.kind.clone() });
    }

    let rows: Vec<GraphRow> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let oid = &e.oid;
            let mut row_refs = by_oid.remove(oid.as_str()).unwrap_or_default();
            row_refs.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
            GraphRow {
                oid: oid.clone(),
                lane: layout.positions[i],
                parents: e.parents.clone(),
                subject: e.subject.clone(),
                author_name: e.author_name.clone(),
                author_email: e.author_email.clone(),
                author_time: e.author_time,
                refs: row_refs,
                is_head: head_oid.as_deref() == Some(oid.as_str()),
            }
        })
        .collect();

    let oid_at = |idx: usize| match entries.get(idx) {
        Some(entry) => entry.oid.clone(),
        None => outside[idx - entries.len()].to_string(),
    };
    let edges = layout
        .edges
        .iter()
        .map(|e| GraphEdge {
            from_oid: oid_at(e.from as usize),
            from_lane: e.from_lane,
            to_oid: oid_at(e.to as usize),
            to_lane: e.to_lane,
            lane: e.lane,
        })
        .collect();

    GraphFeed { head_branch, head_oid, rows, edges }
}

/// Row where the main line of the graph starts: HEAD, or its remote branch
/// when that is only ahead, so commits not pulled yet continue the same line.
fn spine_start(
    entries: &[LogEntry],
    rows: &HashMap<&str, usize>,
    refs: &[RawRef],
    head_oid: Option<&str>,
    head_branch: Option<&str>,
) -> usize {
    let Some(&head) = head_oid.and_then(|oid| rows.get(oid)) else { return 0 };
    let Some(branch) = head_branch else { return head };
    let leads_to_head = |start: usize| {
        let mut row = start;
        while row < head {
            match entries[row].parents.first().and_then(|parent| rows.get(parent.as_str())) {
                Some(&parent) => row = parent,
                None => return false,
            }
        }
        row == head
    };
    refs.iter()
        .filter(|r| r.kind == "remote" && r.name.split_once('/').is_some_and(|(_, name)| name == branch))
        .filter_map(|r| rows.get(r.oid.as_str()).copied())
        .filter(|&row| leads_to_head(row))
        .min()
        .unwrap_or(head)
}

/// Local branches + lightweight/annotated tags + remote-tracking branches
/// by (possibly peeled) objectname. Remote chips (`kind: "remote"`, name
/// keeps the `origin/` prefix) exist because the graph column labels remote
/// branches too, and the branch-drag menus name them ("Rebase main onto
/// origin/main").
async fn fetch_refs(exec: &GitExecutor, repo: &Path) -> Result<Vec<RawRef>, GitError> {
    let run =
        exec.run_ok(repo, &["for-each-ref", REF_FORMAT, "refs/heads", "refs/tags", "refs/remotes"]).await?;
    let mut out = Vec::new();
    for rec in run.stdout.split('\x1e') {
        let rec = rec.trim();
        if rec.is_empty() {
            continue;
        }
        let f: Vec<&str> = rec.split('\x1f').collect();
        if f.len() != 3 {
            continue;
        }
        // An annotated tag names a tag object; the second field is its commit.
        let oid = if f[1].is_empty() { f[0] } else { f[1] };
        let full = f[2];
        let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
            ("branch".to_string(), n.to_string())
        } else if let Some(n) = full.strip_prefix("refs/tags/") {
            ("tag".to_string(), n.to_string())
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            // `refs/remotes/origin/HEAD` is a symbolic pointer, not a branch.
            if n.ends_with("/HEAD") {
                continue;
            }
            ("remote".to_string(), n.to_string())
        } else {
            continue;
        };
        out.push(RawRef { oid: oid.to_string(), name, kind });
    }
    Ok(out)
}

/// Branch name at HEAD, or None when detached. Empty output = unborn branch.
pub async fn head_branch(exec: &GitExecutor, repo: &Path) -> Result<Option<String>, GitError> {
    let run = exec.run(repo, &["symbolic-ref", "--short", "-q", "HEAD"]).await?;
    if run.code == Some(0) {
        let name = run.stdout.trim();
        Ok(if name.is_empty() { None } else { Some(name.to_string()) })
    } else {
        Ok(None) // detached (or no HEAD yet)
    }
}

/// OID at HEAD, or None when there are no commits yet.
pub async fn head_commit_oid(exec: &GitExecutor, repo: &Path) -> Result<Option<String>, GitError> {
    let run = exec.run(repo, &["rev-parse", "--verify", "-q", "HEAD"]).await?;
    if run.code == Some(0) {
        let oid = run.stdout.trim();
        Ok(if oid.is_empty() { None } else { Some(oid.to_string()) })
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(oid: &str, parents: &[&str], subject: &str) -> LogEntry {
        LogEntry {
            oid: oid.to_string(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author_name: "A".to_string(),
            author_email: "a@t.invalid".to_string(),
            author_time: 1_700_000_000,
            subject: subject.to_string(),
        }
    }

    /// The seam contract: a backend only produces `FeedData`; the assembler
    /// owns layout/decoration. Empty entries keep the head state and yield
    /// an empty feed (unborn / detached-at-tip repos).
    #[test]
    fn build_feed_empty_entries_keeps_head() {
        let feed = build_feed(FeedData {
            head: HeadState { oid: None, branch: Some("main".into()) },
            refs: vec![],
            entries: vec![],
        });
        assert!(feed.rows.is_empty() && feed.edges.is_empty());
        assert_eq!(feed.head_branch.as_deref(), Some("main"));
        assert!(feed.head_oid.is_none());
    }

    /// Rows map entries → lanes/refs/head; refs decorate by oid and sort
    /// kind-then-name; every parent edge is drawn once with matching lanes.
    #[test]
    fn build_feed_maps_refs_and_head() {
        let data = FeedData {
            head: HeadState { oid: Some("b".into()), branch: Some("main".into()) },
            refs: vec![
                RawRef { oid: "c".into(), name: "v1.0".into(), kind: "tag".into() },
                RawRef { oid: "b".into(), name: "main".into(), kind: "branch".into() },
                RawRef { oid: "b".into(), name: "zzz".into(), kind: "branch".into() },
            ],
            entries: vec![entry("b", &["c"], "tip"), entry("c", &[], "root")],
        };
        let feed = build_feed(data);

        assert_eq!(feed.rows.len(), 2);
        assert_eq!(feed.rows[0].subject, "tip");
        assert!(feed.rows[0].is_head);
        assert!(!feed.rows[1].is_head);
        // Spine: c is the only parent of b → lane 0 chain.
        assert_eq!(feed.rows[0].lane, 0);
        assert_eq!(feed.rows[1].lane, 0);
        // b carries both branches; kind order puts "branch" before "tag",
        // and same-kind refs sort by name.
        let b_refs: Vec<&str> = feed.rows[0].refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(b_refs, ["main", "zzz"]);
        assert_eq!(feed.rows[1].refs[0].name, "v1.0");
        // One parent edge (parent → child), lanes agree with the rows.
        assert_eq!(feed.edges.len(), 1);
        let e = &feed.edges[0];
        assert_eq!((e.from_oid.as_str(), e.from_lane), ("c", 0));
        assert_eq!((e.to_oid.as_str(), e.to_lane), ("b", 0));
    }

    /// Commits that are not pulled yet continue the main line; a branch that
    /// merely starts at HEAD does not.
    #[test]
    fn main_line_starts_at_the_remote_branch_when_it_is_ahead() {
        let remote =
            |oid: &str, name: &str| RawRef { oid: oid.into(), name: name.into(), kind: "remote".into() };
        let feed = |refs| {
            build_feed(FeedData {
                head: HeadState { oid: Some("h".into()), branch: Some("main".into()) },
                refs,
                entries: vec![entry("x", &["h"], "x"), entry("o", &["h"], "o"), entry("h", &["gone"], "h")],
            })
        };
        let lanes = |feed: &GraphFeed| feed.rows.iter().map(|r| r.lane).collect::<Vec<_>>();
        let ahead = feed(vec![remote("x", "origin/topic"), remote("o", "origin/main")]);
        assert_eq!(lanes(&ahead), [1, 0, 0]);
        assert_eq!(lanes(&feed(vec![remote("x", "origin/topic")])), [1, 2, 0]);
        // The unloaded parent keeps its oid, and its line stays in lane 0.
        let last = ahead.edges.last().unwrap();
        assert_eq!((last.from_oid.as_str(), last.from_lane, last.lane), ("gone", 0, 0));
    }

    /// Identical feed data ⇒ byte-identical output, whichever backend
    /// produced it (the parity bar for a future gix source).
    #[test]
    fn build_feed_is_backend_deterministic() {
        let data = || FeedData {
            head: HeadState { oid: Some("b".into()), branch: None },
            refs: vec![RawRef { oid: "c".into(), name: "v1".into(), kind: "tag".into() }],
            entries: vec![entry("b", &["c"], "tip"), entry("c", &[], "root")],
        };
        let a = serde_json::to_string(&build_feed(data())).unwrap();
        let b = serde_json::to_string(&build_feed(data())).unwrap();
        assert_eq!(a, b);
        assert!(a.contains("\"head_branch\":null"), "detached head survives: {a}");
    }
}
