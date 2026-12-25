//! Commit graph feed: ref decoration + HEAD info laid out with [`gud_graph`].
//!
//! Backend adapter seam (Phase 6 part 6l): [`GraphSource`] is the
//! data-source contract; [`CliGraphSource`] (git text protocol) is the
//! shipped implementation. A gitoxide backend can be added later behind the
//! same trait. All backends assemble through
//! [`build_feed`], so identical feed data yields byte-identical output.

use std::collections::HashMap;
use std::future::Future;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use gud_graph::model::{Ref, RefKind, CHUNK};
use gud_graph::{GraphModel, ModelBuilder, NewCommit, Oid};
use serde::Serialize;
use tokio::sync::oneshot;

use crate::executor::{GitError, GitExecutor};
use crate::ops::log::{parse_log, LogEntry};

/// A ref pointing at a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefInfo {
    /// Short name: `main`, `v1.2.0` (prefix stripped).
    pub name: String,
    /// `branch` or `tag`.
    pub kind: String,
}

/// One rendered graph row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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

impl GraphRow {
    /// A row of a history that was read with [`stream`].
    pub fn of(model: &GraphModel, row: u32) -> Option<Self> {
        let commit = model.commit(row)?;
        let info = |r: &Ref| {
            let kind = match r.kind {
                RefKind::Branch => "branch",
                RefKind::Remote => "remote",
                RefKind::Tag => "tag",
            };
            RefInfo { name: r.name.to_string(), kind: kind.into() }
        };
        Some(Self {
            oid: commit.oid.to_string(),
            lane: commit.lane,
            parents: model.parents(row).iter().map(Oid::to_string).collect(),
            subject: commit.subject.into(),
            author_name: commit.author.name.to_string(),
            author_email: commit.author.email.to_string(),
            author_time: commit.time,
            refs: model.refs(row).into_iter().flat_map(|refs| refs.all()).map(info).collect(),
            is_head: model.head_row == Some(row),
        })
    }
}

/// One drawable edge (parent → child), lane-resolved. A `from_oid` without a
/// row is a parent beyond the loaded commits: the line runs off the bottom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphEdge {
    pub from_oid: String,
    pub from_lane: u32,
    pub to_oid: String,
    pub to_lane: u32,
    /// The lane the line runs down between the two rows.
    pub lane: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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

/// A `git log` over the history, and what it reads from stdin.
struct Walk {
    args: Vec<String>,
    input: Option<String>,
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
    async fn entries(
        &self,
        repo: &Path,
        limit: Option<usize>,
        exclude: &[String],
        head_oid: Option<&str>,
    ) -> Result<Vec<LogEntry>, GitError> {
        let Walk { args, input } = self.walk(repo, limit, exclude, head_oid, &[LOG_FORMAT]).await?;
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let exec = self.exec.plain().await;
        // Lossy: one commit in an undeclared encoding must not hide the rest.
        let run = match input {
            Some(input) => exec.run_lossy_with_stdin(repo, &refs, input.as_bytes()).await?,
            None => exec.run_lossy(repo, &refs).await?,
        };
        if run.code != Some(0) {
            return Err(GitError::Failed { code: run.code, stderr: run.stderr });
        }
        Ok(parse_log(&run.stdout))
    }

    /// The command that walks the history from every branch and tag.
    /// With a non-empty `exclude`, those are replaced by the visible local
    /// branches + `--remotes` + the head oid: hidden-branch tips leave the
    /// walk, everything else (remote refs, tags reachable from visible refs,
    /// HEAD) stays.
    async fn walk(
        &self,
        repo: &Path,
        limit: Option<usize>,
        exclude: &[String],
        head_oid: Option<&str>,
        output: &[&str],
    ) -> Result<Walk, GitError> {
        // The encoding is what this app reads, and signatures would stand between
        // the commits, whatever the user set for Git.
        let mut args: Vec<String> =
            ["log", "--topo-order", "--encoding=UTF-8", "--no-show-signature"].map(String::from).to_vec();
        let mut input = None;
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
            input = Some(lines.join("\n") + "\n");
        }
        if let Some(n) = limit {
            args.extend(["--max-count".to_string(), n.to_string()]);
        }
        args.extend(output.iter().map(|arg| arg.to_string()));
        // Or HEAD could also mean a file of that name.
        args.push("--".to_string());
        Ok(Walk { args, input })
    }

    /// Full names (`refs/heads/main`) of the local branches not in `exclude`,
    /// which holds the short names Git gives them: `heads/v1` when there is a
    /// tag `v1` as well.
    async fn visible_branches(&self, repo: &Path, exclude: &[String]) -> Result<Vec<String>, GitError> {
        let format = "--format=%(refname:short) %(refname)";
        let run = self.exec.plain().await.run_ok(repo, &["for-each-ref", format, "refs/heads"]).await?;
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
        let head = head(self.exec, repo).await?;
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
    list_refs(exec, repo).await.map(|listed| parse_refs(&listed))
}

/// Also has the refs that replace one commit by another, which are not shown.
async fn list_refs(exec: &GitExecutor, repo: &Path) -> Result<String, GitError> {
    let args = ["for-each-ref", REF_FORMAT, "refs/heads", "refs/tags", "refs/remotes", "refs/replace"];
    exec.plain().await.run_ok(repo, &args).await.map(|run| run.stdout)
}

fn parse_refs(listed: &str) -> Vec<RawRef> {
    let mut out = Vec::new();
    for rec in listed.split('\x1e') {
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
    out
}

/// Fields that end with NUL, the only character none of them can contain.
const STREAM_OUTPUT: [&str; 2] = ["-z", "--pretty=tformat:%H%x00%P%x00%an%x00%ae%x00%at%x00%s"];
const STREAM_FIELDS: usize = 6;

/// Least time between two models, so that drawing keeps up with reading.
const PUBLISH_EVERY: Duration = Duration::from_millis(100);

/// How [`stream`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Streamed {
    /// The last model has all there is to have.
    Finished,
    Cancelled,
    /// It is still the history that was known.
    Unchanged,
}

/// Stands for everything a history depends on: HEAD, all refs, where a shallow
/// repository ends, and what was asked for. The same one means the same history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryState(u64);

/// Reads the history for the native interface and hands out a model of what is
/// there so far: soon after the first [`CHUNK`] commits, then about ten times a
/// second, then the last. Later ones only add to earlier ones.
///
/// Commits, order and lanes are those of [`graph`], except that the main line
/// has lane 0 from the start even if HEAD is far down. `limit` caps the commits
/// (None = all); [`GraphModel::complete`] tells whether any were left out.
/// `hidden` names local branches to keep out of the walk.
///
/// When Git fails halfway, or prints something that is no commit, what was read
/// has been handed out before the error.
/// `cancel` stops Git; what was handed out by then stays as it is.
pub async fn stream(
    exec: &GitExecutor,
    repo: &Path,
    hidden: &[String],
    limit: Option<usize>,
    cancel: impl Future<Output = ()>,
    mut on_model: impl FnMut(Arc<GraphModel>),
) -> Result<Streamed, GitError> {
    stream_if_changed(exec, repo, hidden, limit, None, cancel, |_, model| on_model(model)).await
}

/// The same, but when nothing has changed since `known`, which came with the
/// models of an earlier call, the history is not read and no model is handed
/// out. That is found out in the time a few short Git commands take.
pub async fn stream_if_changed(
    exec: &GitExecutor,
    repo: &Path,
    hidden: &[String],
    limit: Option<usize>,
    known: Option<HistoryState>,
    cancel: impl Future<Output = ()>,
    mut on_model: impl FnMut(HistoryState, Arc<GraphModel>),
) -> Result<Streamed, GitError> {
    let mut cancel = pin!(cancel);
    let exec = &exec.plain().await;
    // One more than wanted shows whether there are more.
    let ask = limit.map(|n| n.saturating_add(1));
    let start = async {
        // The state first: what changes while the history is read is then found
        // the next time.
        let start = Start::read(exec, repo, hidden, limit).await?;
        if known == Some(start.state) {
            return Ok(None);
        }
        let walk = match &start.head {
            Some(head) => {
                let source = CliGraphSource::new(exec);
                Some(source.walk(repo, ask, hidden, Some(head), &STREAM_OUTPUT).await?)
            }
            None => None,
        };
        Ok::<_, GitError>(Some((start, walk)))
    };
    let start = tokio::select! {
        biased;
        () = &mut cancel => return Ok(Streamed::Cancelled),
        start = start => start?,
    };
    let Some((Start { head, branch, refs, state }, walk)) = start else {
        return Ok(Streamed::Unchanged);
    };
    let mut on_model = |model| on_model(state, model);
    let branch = branch.as_deref();
    let (Some(head), Some(walk)) = (head, walk) else {
        on_model(Arc::new(ModelBuilder::new(None, branch, vec![], []).finish(true)));
        return Ok(Streamed::Finished);
    };

    // Both at the same time: either may take Git through the whole history
    // before it prints anything. The first commit waits for the main line.
    let (stop, stopped) = oneshot::channel::<()>();
    let (found, main_line_found) = oneshot::channel();
    let find = async {
        let stopped = async { drop(stopped.await) };
        let _ = found.send(main_line(exec, repo, &head, branch, &refs, stopped).await);
    };
    let mut reading = None;
    let on_output = async {
        let main_line = main_line_found.await.unwrap_or_default();
        let builder = ModelBuilder::new(Oid::from_hex(&head), branch, main_line, labels(&refs));
        let reading = reading.insert(Reading::new(builder, limit));
        |bytes: &[u8]| reading.read(bytes, Instant::now, &mut on_model)
    };
    let cancel = async {
        cancel.await;
        let _ = stop.send(());
    };
    let args: Vec<&str> = walk.args.iter().map(String::as_str).collect();
    let input = walk.input.unwrap_or_default();
    let (run, ()) = tokio::join!(exec.run_reading(repo, &args, input.as_bytes(), on_output, cancel), find);
    match (run?, reading) {
        (Some((code, stderr)), Some(reading)) => {
            reading.finish(code, stderr, on_model)?;
            Ok(Streamed::Finished)
        }
        _ => Ok(Streamed::Cancelled),
    }
}

/// What [`stream`] has read so far.
struct Reading {
    builder: ModelBuilder,
    records: Records,
    limit: Option<usize>,
    /// There are more commits than `limit`.
    more: bool,
    /// Something could not be understood.
    strange: bool,
    published: Option<Instant>,
}

impl Reading {
    fn new(builder: ModelBuilder, limit: Option<usize>) -> Self {
        let records = Records::default();
        Self { builder, records, limit, more: false, strange: false, published: None }
    }

    /// `now` is asked once for each full chunk.
    fn read(&mut self, bytes: &[u8], now: impl Fn() -> Instant, mut on_model: impl FnMut(Arc<GraphModel>)) {
        let Self { builder, records, limit, more, strange, published } = self;
        records.read(bytes, |[oid, parents, author_name, author_email, time, subject]| {
            let parents: Option<Vec<Oid>> = parents.split_whitespace().map(Oid::from_hex).collect();
            let (Some(oid), Some(parents)) = (Oid::from_hex(oid), parents) else {
                *strange = true;
                return;
            };
            if limit.is_some_and(|limit| builder.len() as usize >= limit) {
                *more = true;
                return;
            }
            let (time, subject) = (time.parse().unwrap_or(0), subject.trim_end());
            builder.push(&NewCommit { oid, parents: &parents, author_name, author_email, time, subject });
            if !(builder.len() as usize).is_multiple_of(CHUNK) {
                return;
            }
            let now = now();
            if published.is_none_or(|last| now.duration_since(last) >= PUBLISH_EVERY) {
                on_model(Arc::new(builder.model(false)));
                *published = Some(now);
            }
        });
    }

    /// Hands out the last model, once Git has ended.
    fn finish(
        self,
        code: Option<i32>,
        stderr: String,
        mut on_model: impl FnMut(Arc<GraphModel>),
    ) -> Result<(), GitError> {
        let failed = code != Some(0);
        let strange = self.strange || !self.records.is_empty();
        let error = failed || strange;
        if !error || !self.builder.is_empty() {
            on_model(Arc::new(self.builder.finish(!error && !self.more)));
        }
        if failed {
            return Err(GitError::Failed { code, stderr });
        }
        if strange {
            let why = "git log printed something that is not a commit";
            return Err(GitError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, why)));
        }
        Ok(())
    }
}

/// What has to be known before Git is asked for the history.
struct Start {
    head: Option<String>,
    branch: Option<String>,
    refs: Vec<RawRef>,
    state: HistoryState,
}

impl Start {
    async fn read(
        exec: &GitExecutor,
        repo: &Path,
        hidden: &[String],
        limit: Option<usize>,
    ) -> Result<Self, GitError> {
        let (head, refs) = tokio::join!(head(exec, repo), list_refs(exec, repo));
        // Refs can be read without any commit, but not without a repository.
        let (HeadState { oid: head, branch }, refs) = (head?, refs?);
        let mut hidden: Vec<&String> = hidden.iter().collect();
        hidden.sort_unstable();
        let mut hasher = DefaultHasher::new();
        (&head, &branch, &refs, history_ends(repo), hidden, limit).hash(&mut hasher);
        Ok(Self { head, branch, refs: parse_refs(&refs), state: HistoryState(hasher.finish()) })
    }
}

/// What says where the history of a shallow repository ends, or that a commit
/// has other parents than it says. Both change without any ref. Mostly neither
/// file is there.
fn history_ends(repo: &Path) -> [Option<Vec<u8>>; 2] {
    let text = |file: &Path| std::fs::read_to_string(file).ok();
    let git = repo.join(".git");
    // A worktree and a submodule have a file there that says where to look, and
    // a worktree shares its history with the others.
    let folder = text(&git).and_then(|link| Some(repo.join(link.strip_prefix("gitdir:")?.trim())));
    let folder = folder.unwrap_or(git);
    let shared = text(&folder.join("commondir")).map(|link| folder.join(link.trim()));
    let folder = shared.unwrap_or(folder);
    ["shallow", "info/grafts"].map(|file| std::fs::read(folder.join(file)).ok())
}

fn labels(refs: &[RawRef]) -> impl Iterator<Item = (Oid, Ref)> + '_ {
    refs.iter().filter_map(|r| {
        let kind = match r.kind.as_str() {
            "branch" => RefKind::Branch,
            "remote" => RefKind::Remote,
            _ => RefKind::Tag,
        };
        Some((Oid::from_hex(&r.oid)?, Ref { kind, name: r.name.as_str().into() }))
    })
}

/// Commits where the main line may start, as in [`spine_start`], but found
/// without the rows: remote branches of the same name that are only ahead of
/// HEAD, else HEAD. `cancel` stops Git.
async fn main_line(
    exec: &GitExecutor,
    repo: &Path,
    head: &str,
    branch: Option<&str>,
    refs: &[RawRef],
    cancel: impl Future<Output = ()>,
) -> Vec<Oid> {
    let mut tips: Vec<&str> = refs
        .iter()
        .filter(|r| r.kind == "remote" && r.oid != head)
        .filter(|r| r.name.split_once('/').is_some_and(|(_, name)| Some(name) == branch))
        .map(|r| r.oid.as_str())
        .collect();
    tips.sort_unstable();
    tips.dedup();
    if tips.is_empty() {
        return Oid::from_hex(head).into_iter().collect();
    }
    let output = first_parents(exec, repo, head, &tips, cancel).await;
    let first_parents = output.lines().filter_map(|line| {
        let mut oids = line.split(' ');
        Some((oids.next()?, oids.next()?))
    });
    let mut starts = only_ahead(head, &tips, &first_parents.collect());
    if starts.is_empty() {
        starts.push(head);
    }
    starts.into_iter().filter_map(Oid::from_hex).collect()
}

/// A line for each commit from `tips` along first parents down to what HEAD has
/// as well: its id, then those of its parents. All in one run, because every
/// fork may be a remote. Empty when Git fails, which is no reason to show no
/// history.
async fn first_parents(
    exec: &GitExecutor,
    repo: &Path,
    head: &str,
    tips: &[&str],
    cancel: impl Future<Output = ()>,
) -> String {
    let args = ["log", "--first-parent", "--no-show-signature", "--pretty=tformat:%H %P", "--stdin", "--"];
    let input = format!("{}\n^{head}\n", tips.join("\n"));
    let mut output = Vec::new();
    let on_output = std::future::ready(|bytes: &[u8]| output.extend_from_slice(bytes));
    match exec.run_reading(repo, &args, input.as_bytes(), on_output, cancel).await {
        Ok(Some((Some(0), _))) => String::from_utf8(output).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Those of `tips` whose first parents lead to `head`, without the ones further
/// down the same line, which cannot come first. Looks at each commit once.
fn only_ahead<'a>(
    head: &'a str,
    tips: &[&'a str],
    first_parents: &HashMap<&'a str, &'a str>,
) -> Vec<&'a str> {
    let mut leads_to_head = HashMap::from([(head, true)]);
    let mut starts = Vec::new();
    for &tip in tips {
        let (mut at, mut passed) = (tip, Vec::new());
        let leads = loop {
            if let Some(&known) = leads_to_head.get(at) {
                break known;
            }
            passed.push(at);
            match first_parents.get(at) {
                Some(&parent) => at = parent,
                None => break false,
            }
        };
        if leads && !passed.is_empty() {
            starts.retain(|&start| start != at);
            starts.push(tip);
        }
        leads_to_head.extend(passed.into_iter().map(|oid| (oid, leads)));
    }
    starts
}

/// Puts the records of [`STREAM_OUTPUT`] together from pieces that end anywhere.
#[derive(Default)]
struct Records {
    /// The start of a record that has not ended yet, and where its fields end.
    rest: Vec<u8>,
    ends: Vec<usize>,
    seen: usize,
}

impl Records {
    /// No record has started that has not ended.
    fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    fn read(&mut self, bytes: &[u8], mut on_record: impl FnMut([&str; STREAM_FIELDS])) {
        self.rest.extend_from_slice(bytes);
        let mut start = 0;
        while let Some(length) = self.rest[self.seen..].iter().position(|&byte| byte == 0) {
            self.ends.push(self.seen + length);
            self.seen += length + 1;
            if self.ends.len() < STREAM_FIELDS {
                continue;
            }
            let mut from = start;
            // Lossy: one commit in an undeclared encoding must not hide the rest.
            let fields: [_; STREAM_FIELDS] = std::array::from_fn(|field| {
                let bytes = &self.rest[from..self.ends[field]];
                from = self.ends[field] + 1;
                String::from_utf8_lossy(bytes)
            });
            on_record(std::array::from_fn(|field| &*fields[field]));
            self.ends.clear();
            start = self.seen;
        }
        self.rest.drain(..start);
        self.seen = self.rest.len();
        self.ends.iter_mut().for_each(|end| *end -= start);
    }
}

/// Both of the following with one command, except before the first commit.
async fn head(exec: &GitExecutor, repo: &Path) -> Result<HeadState, GitError> {
    let exec = &exec.plain().await;
    // `loose` shortens the name as `symbolic-ref --short` does.
    let run = exec.run(repo, &["rev-parse", "HEAD", "--abbrev-ref=loose", "HEAD"]).await?;
    let mut said = run.stdout.lines();
    if let (Some(0), Some(oid), Some(branch), None) = (run.code, said.next(), said.next(), said.next()) {
        // Of a detached one it can only say the same again.
        let branch = Some(branch).filter(|&name| name != "HEAD").map(String::from);
        return Ok(HeadState { oid: Some(oid.to_string()), branch });
    }
    Ok(HeadState { oid: head_commit_oid(exec, repo).await?, branch: head_branch(exec, repo).await? })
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

    /// Without its limits Git would go through all of a long history, or every
    /// merged branch, before the first commit is shown.
    #[tokio::test]
    async fn the_main_line_is_looked_for_no_further_than_head() {
        let exec = GitExecutor::system();
        let dir = tempfile::TempDir::new().unwrap();
        exec.run_ok(dir.path(), &["init", "-q", "-b", "main"]).await.unwrap();
        // 20 commits, then two more on origin/main; the first merges three.
        let commits =
            [("heads/main", 20, None), ("heads/topic", 3, None), ("remotes/origin/main", 2, Some(23))];
        let (mut import, mut mark) = (String::new(), 0);
        for (branch, count, mut merge) in commits {
            for nth in 0..count {
                mark += 1;
                import +=
                    &format!("commit refs/{branch}\nmark :{mark}\ncommitter C <c@t.invalid> {mark} +0000\n");
                import += "data 0\n";
                if nth == 0 && mark > 1 {
                    import += "from :20\n";
                }
                import += &merge.take().map(|topic| format!("merge :{topic}\n")).unwrap_or_default();
            }
        }
        exec.run_with_stdin(dir.path(), &["fast-import", "--quiet"], import.as_bytes()).await.unwrap();
        let refs = fetch_refs(&exec, dir.path()).await.unwrap();
        let oid = |name: &str| refs.iter().find(|r| r.name == name).unwrap().oid.as_str();
        let (head, tip) = (oid("main"), oid("origin/main"));
        let output = first_parents(&exec, dir.path(), head, &[tip], std::future::pending()).await;
        assert_eq!(output.lines().count(), 2, "{output}");
        assert!(output.starts_with(tip) && output.contains(&format!(" {head} {}", oid("topic"))), "{output}");
    }

    fn record(oid: usize, parents: &str) -> String {
        format!("{oid:040x}\0{parents}\0A\0a@t.invalid\01700000000\0Commit {oid}\0")
    }

    fn reading() -> Reading {
        Reading::new(ModelBuilder::new(None, None, vec![], []), None)
    }

    /// The first commits at once, then about ten times a second.
    #[test]
    fn models_follow_each_other_ten_times_a_second() {
        let mut reading = reading();
        let start = Instant::now();
        let mut shown = Vec::new();
        for chunk in 0..100 {
            let text: String = (chunk * CHUNK..(chunk + 1) * CHUNK).map(|n| record(n, "")).collect();
            // A chunk every 30 ms.
            let now = || start + Duration::from_millis(30 * chunk as u64);
            reading.read(text.as_bytes(), now, |model| shown.push((chunk, model.len() as usize)));
        }
        let expected: Vec<_> = (0..100).step_by(4).map(|chunk| (chunk, (chunk + 1) * CHUNK)).collect();
        assert_eq!(shown, expected);
    }

    /// Half a history must not look like all of it.
    #[test]
    fn what_is_no_commit_is_an_error() {
        let good = record(1, "") + &record(2, &format!("{:040x}", 1));
        let finish = |text: &str, code: i32| {
            let mut reading = reading();
            reading.read(text.as_bytes(), Instant::now, |_| panic!("not yet"));
            let mut last = None;
            let result = reading.finish(Some(code), "why".into(), |model| last = Some(model));
            (result, last.map(|model| (model.len(), model.complete)))
        };
        assert!(matches!(finish(&good, 0), (Ok(()), Some((2, true)))));
        let signature = format!("No signature\n{}", record(3, ""));
        for strange in [signature, record(3, "main"), "warning".to_string(), "\0\0".to_string()] {
            let (result, shown) = finish(&(good.clone() + &strange), 0);
            assert!(matches!(result, Err(GitError::Io(_))), "{strange:?}: {result:?}");
            assert_eq!(shown, Some((2, false)), "{strange:?}");
            // Nothing was understood: no empty history.
            assert!(matches!(finish(&strange, 0), (Err(GitError::Io(_)), None)), "{strange:?}");
            // What Git says itself is the better reason.
            assert!(matches!(finish(&strange, 128), (Err(GitError::Failed { .. }), None)), "{strange:?}");
        }
    }

    #[test]
    fn the_main_line_starts_at_the_tips_that_are_only_ahead() {
        // c > b > a > HEAD, x > a, y > something HEAD has as well.
        let parents =
            HashMap::from([("c", "b"), ("b", "a"), ("a", "h"), ("x", "a"), ("y", "old"), ("r", "")]);
        for (tips, starts) in [
            // Of one line the first counts, in whatever order they are asked.
            (&["a", "c", "b"][..], &["c"][..]),
            (&["c", "b", "a"], &["c"]),
            (&["b", "x"], &["b", "x"]),
            (&["x", "a", "c"], &["x", "c"]),
            // Split off, without a common commit, behind.
            (&["y", "r", "old"], &[]),
            (&["y", "a"], &["a"]),
        ] {
            assert_eq!(only_ahead("h", tips, &parents), starts, "{tips:?}");
        }
    }
}
