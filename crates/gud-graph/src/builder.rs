//! Builds a [`GraphModel`] while the history is still being read.
//!
//! [`LaneBuilder`] gives every commit and line the lane that
//! [`assign_lanes`](crate::assign_lanes) would give it, but one commit at a
//! time, and it only looks at the lanes that wait for that commit.
#![cfg_attr(
    not(test),
    warn(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)
)]

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::model::{
    window_ends_at, Author, Chunk, GraphModel, Line, Oid, OidMap, Ref, RefKind, Refs, Row, Rows, CHUNK,
};

/// A lane that waits for a commit, once for each line in it.
#[derive(Debug)]
struct Wait {
    lane: u32,
    /// Number of the line; None where the main line has not started yet.
    line: Option<u32>,
    /// The line starts at a commit in the same lane.
    own: bool,
}

/// What one commit changes.
#[derive(Debug, Default)]
pub struct Step {
    pub lane: u32,
    /// Lane of the line to each parent, in order. Lines are numbered from 0.
    pub started: Vec<u32>,
    /// Lines that end at this commit: their number, and the lane whose colour
    /// they have from now on. Until then it is their own.
    pub ended: Vec<(u32, u32)>,
}

/// Lanes for a history that arrives commit by commit, newest first and children
/// before parents.
#[derive(Debug)]
pub struct LaneBuilder {
    /// Commits that lines lead to, with their lanes from left to right.
    waiting: OidMap<Vec<Wait>>,
    /// Commits of which the first to come starts the main line.
    main_line: Vec<Oid>,
    main_line_open: bool,
    free: BinaryHeap<Reverse<u32>>,
    lanes: u32,
    lines: u32,
    /// Emptied lists, to be used again.
    spare: Vec<Vec<Wait>>,
}

impl LaneBuilder {
    /// Lane 0 is kept for the first-parent chain that starts at one of these
    /// commits, whichever comes first; without any, at the first commit.
    pub fn new(main_line: Vec<Oid>) -> Self {
        let mut waiting = OidMap::default();
        // Others can only join the line when it is known where it starts.
        if let [only] = main_line[..] {
            waiting.insert(only, vec![Wait { lane: 0, line: None, own: false }]);
        }
        Self {
            waiting,
            main_line_open: main_line.len() != 1,
            main_line,
            free: BinaryHeap::new(),
            lanes: 1,
            lines: 0,
            spare: Vec::new(),
        }
    }

    /// Lanes in use so far, by commits or by lines passing them.
    pub fn lanes(&self) -> u32 {
        self.lanes
    }

    /// Lines whose parent has not come yet, by number.
    pub fn open_lines(&self) -> Vec<(u32, Oid)> {
        let lines = self.waiting.iter().flat_map(|(oid, waits)| waits.iter().map(move |w| (w.line, *oid)));
        let mut open: Vec<_> = lines.filter_map(|(line, oid)| Some((line?, oid))).collect();
        open.sort_unstable();
        open
    }

    fn free_lane(&mut self) -> u32 {
        if let Some(Reverse(lane)) = self.free.pop() {
            return lane;
        }
        self.lanes += 1;
        self.lanes - 1
    }

    fn start_line(&mut self, parent: Oid, lane: u32, own: bool, step: &mut Step) {
        let waits = self.waiting.entry(parent).or_insert_with(|| self.spare.pop().unwrap_or_default());
        let at = waits.partition_point(|wait| wait.lane <= lane);
        waits.insert(at, Wait { lane, line: Some(self.lines), own });
        self.lines += 1;
        step.started.push(lane);
    }

    /// Places the next commit; `step` is overwritten.
    pub fn push(&mut self, oid: &Oid, parents: &[Oid], step: &mut Step) {
        step.started.clear();
        step.ended.clear();
        let mut waits = self.waiting.remove(oid).unwrap_or_default();
        let starts_main_line =
            self.main_line_open && (self.main_line.is_empty() || self.main_line.contains(oid));
        if starts_main_line {
            self.main_line_open = false;
        }
        // It goes to the leftmost lane that waits for it.
        let lane = if starts_main_line {
            0
        } else {
            waits.first().map(|wait| wait.lane).unwrap_or_else(|| self.free_lane())
        };
        step.lane = lane;

        // Every line that waited for this commit ends here.
        for lines in waits.chunk_by(|a, b| a.lane == b.lane) {
            let Some(ending) = lines.first().map(|wait| wait.lane) else { continue };
            let has_commits = ending == lane || lines.iter().any(|wait| wait.own);
            let hue = if has_commits { ending } else { lane };
            step.ended.extend(lines.iter().filter_map(|wait| Some((wait.line?, hue))));
            if ending != lane {
                self.free.push(Reverse(ending));
            }
        }
        waits.clear();
        if waits.capacity() > 0 && self.spare.len() < 1024 {
            self.spare.push(waits);
        }

        // Its lane goes on to the first parent. Every other one gets a line that
        // joins a lane already waiting for it, or a free one.
        match parents.first() {
            Some(&first) => self.start_line(first, lane, true, step),
            None if lane > 0 => self.free.push(Reverse(lane)),
            None => {}
        }
        for &parent in parents.iter().skip(1) {
            let joined = self.waiting.get(&parent).and_then(|waits| waits.first()).map(|wait| wait.lane);
            let line = joined.unwrap_or_else(|| self.free_lane());
            self.start_line(parent, line, line == lane, step);
        }
    }
}

/// A commit as Git tells it.
#[derive(Debug, Clone, Copy)]
pub struct NewCommit<'a> {
    pub oid: Oid,
    pub parents: &'a [Oid],
    pub author_name: &'a str,
    pub author_email: &'a str,
    /// Unix seconds.
    pub time: i64,
    pub subject: &'a str,
}

/// Appends without what would break a line of text.
fn push_line(text: &mut String, from: &str) {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if from.contains(breaks) {
        text.extend(from.chars().map(|c| if breaks(c) { ' ' } else { c }));
    } else {
        text.push_str(from);
    }
}

/// Collects commits and hands out models of what there is so far.
#[derive(Debug)]
pub struct ModelBuilder {
    /// Everything but the chunk being filled.
    model: GraphModel,
    lanes: LaneBuilder,
    /// The chunk being filled.
    rows: Rows,
    lines: Vec<Line>,
    first_line: u32,
    index: Vec<u64>,
    refs: OidMap<Vec<Ref>>,
    author_ids: HashMap<String, u32>,
    /// Name and email of the last author, as in `author_ids`, and its number.
    author: (String, u32),
    step: Step,
}

impl ModelBuilder {
    /// `main_line` as for [`LaneBuilder::new`]. `refs` label the commits they
    /// name, in whatever order those come.
    pub fn new(
        head_oid: Option<Oid>,
        head_branch: Option<&str>,
        main_line: Vec<Oid>,
        refs: impl IntoIterator<Item = (Oid, Ref)>,
    ) -> Self {
        let mut by_oid = OidMap::<Vec<Ref>>::default();
        for (oid, label) in refs {
            by_oid.entry(oid).or_default().push(label);
        }
        Self {
            model: GraphModel { head_oid, head_branch: head_branch.map(Arc::from), ..Default::default() },
            lanes: LaneBuilder::new(main_line),
            rows: Rows::default(),
            lines: Vec::new(),
            first_line: 0,
            index: Vec::new(),
            refs: by_oid,
            author_ids: HashMap::new(),
            author: (String::new(), 0),
            step: Step::default(),
        }
    }

    pub fn len(&self) -> u32 {
        self.model.len
    }

    pub fn is_empty(&self) -> bool {
        self.model.len == 0
    }

    pub fn push(&mut self, commit: &NewCommit) {
        let row = self.model.len;
        let at = self.rows.rows.len() as u32;
        self.lanes.push(&commit.oid, commit.parents, &mut self.step);
        for at in 0..self.step.ended.len() {
            if let Some(&(line, hue)) = self.step.ended.get(at) {
                self.end_line(line, row, hue);
            }
        }
        let line = |&lane: &u32| Line { child: row, parent: Line::NOT_LOADED, lane, hue: lane };
        self.lines.extend(self.step.started.iter().map(line));

        push_line(&mut self.rows.text, commit.subject);
        let author = self.author(commit.author_name, commit.author_email);
        self.rows.oids.extend_from_slice(commit.oid.as_bytes());
        self.rows.rows.push(Row {
            time: commit.time,
            lane: self.step.lane,
            author,
            text_end: self.rows.text.len() as u32,
            line_end: self.lines.len() as u32,
        });
        self.index.push(commit.oid.index_entry(row));

        let is_head = self.model.head_oid == Some(commit.oid);
        if is_head {
            self.model.head_row = Some(row);
        }
        if let Some(mut list) = self.refs.remove(&commit.oid) {
            list.sort_unstable();
            let current =
                self.model.head_branch.as_deref().filter(|_| is_head).and_then(|branch| {
                    list.iter().position(|r| r.kind == RefKind::Branch && *r.name == *branch)
                });
            self.rows.refs.push((at, Refs { list: list.into(), current }));
        }

        self.model.len += 1;
        if window_ends_at(self.model.len) {
            self.model.lanes.push(self.lanes.lanes());
        }
        if self.rows.rows.len() == CHUNK {
            self.seal();
        }
    }

    fn end_line(&mut self, number: u32, row: u32, hue: u32) {
        let end = |line: Option<&mut Line>| {
            if let Some(line) = line {
                line.parent = row;
                line.hue = hue;
            }
        };
        if let Some(at) = number.checked_sub(self.first_line) {
            return end(self.lines.get_mut(at as usize));
        }
        let chunks = &mut self.model.chunks;
        let after = chunks.partition_point(|chunk| chunk.first_line <= number);
        if let Some(chunk) = after.checked_sub(1).and_then(|at| chunks.get_mut(at)) {
            // Copies the lines first if a model has them that was handed out.
            end(Arc::make_mut(&mut chunk.lines).get_mut((number - chunk.first_line) as usize));
        }
    }

    fn author(&mut self, name: &str, email: &str) -> u32 {
        let known = &self.author.0;
        let same = known.strip_prefix(name).and_then(|rest| rest.strip_prefix('\0')) == Some(email);
        if same && !known.is_empty() {
            return self.author.1;
        }
        let key = format!("{name}\0{email}");
        let id = match self.author_ids.get(&key) {
            Some(&id) => id,
            None => {
                let mut line = String::new();
                push_line(&mut line, name);
                let id = self.model.authors.len() as u32;
                Arc::make_mut(&mut self.model.authors)
                    .push(Author { name: line.into(), email: email.into() });
                self.author_ids.insert(key.clone(), id);
                id
            }
        };
        self.author = (key, id);
        id
    }

    /// Starts a new chunk.
    fn seal(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.oids.shrink_to_fit();
        rows.text.shrink_to_fit();
        rows.rows.shrink_to_fit();
        rows.refs.shrink_to_fit();
        let first_line = self.first_line;
        self.first_line += self.lines.len() as u32;
        let lines = Arc::from(self.lines.as_slice());
        self.lines.clear();
        self.model.chunks.push(Chunk { rows: Arc::new(rows), lines, first_line });
        self.rows.entering = self.lanes.open_lines().iter().map(|(line, _)| *line).collect();

        // Pieces of the index at least halve in size from one to the next, so
        // there are few to search and each entry is seldom moved.
        self.index.sort_unstable();
        let mut piece = std::mem::take(&mut self.index);
        while let Some(last) = self.model.index.pop_if(|last| last.len() <= piece.len()) {
            piece.extend_from_slice(&last);
            piece.sort(); // two sorted runs, which it merges
        }
        self.model.index.push(piece.into());
    }

    /// The commits so far. `complete` when there are no others.
    pub fn model(&self, complete: bool) -> GraphModel {
        static REVISION: AtomicU64 = AtomicU64::new(1);
        let mut model = self.model.clone();
        model.revision = REVISION.fetch_add(1, Ordering::Relaxed);
        model.complete = complete;
        model.lanes.push(self.lanes.lanes());
        if !self.rows.rows.is_empty() {
            model.chunks.push(Chunk {
                rows: Arc::new(self.rows.clone()),
                lines: Arc::from(self.lines.as_slice()),
                first_line: self.first_line,
            });
            let mut piece = self.index.clone();
            piece.sort_unstable();
            model.index.push(piece.into());
        }
        model.unloaded = self.lanes.open_lines().into();
        model
    }

    /// The last model. A parent that came before its child, which Git never
    /// does, is no reason to draw a line to nowhere.
    pub fn finish(mut self, complete: bool) -> GraphModel {
        let model = self.model(complete);
        let lost: Vec<_> =
            model.unloaded.iter().filter_map(|(line, oid)| Some((*line, model.row_of(oid)?))).collect();
        if lost.is_empty() {
            return model;
        }
        drop(model);
        for (line, row) in lost {
            // Lines only show below their child, so this one is gone.
            self.end_line(line, row, 0);
        }
        self.model(complete)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;
    use crate::layout::{assign_lanes, GraphCommit, LaneLayout};
    use crate::samples::{oid, random_history, random_history_of, Rng};

    fn oids(rows: &[u32]) -> Vec<Oid> {
        rows.iter().map(|&row| oid(row)).collect()
    }

    fn push(builder: &mut ModelBuilder, row: u32, parents: &[Oid]) {
        let subject = format!("Commit {row}");
        let (author_name, author_email) = if row.is_multiple_of(3) { ("Ann", "a@x") } else { ("Bo", "b@x") };
        let time = 1_700_000_000 - i64::from(row);
        let oid = oid(row);
        builder.push(&NewCommit { oid, parents, author_name, author_email, time, subject: &subject });
    }

    fn build(commits: &[GraphCommit], spine: u32) -> ModelBuilder {
        let mut builder = ModelBuilder::new(Some(oid(spine)), Some("main"), vec![oid(spine)], []);
        for (row, commit) in commits.iter().enumerate() {
            push(&mut builder, row as u32, &oids(&commit.parents));
        }
        builder
    }

    /// Lines as the web interface draws them, `bucketEdges` in `layout.ts`:
    /// child, parent, lane and hue.
    fn web_lines(layout: &LaneLayout) -> Vec<(u32, u32, u32, u32)> {
        let len = layout.positions.len() as u32;
        let inhabited: HashSet<_> = layout
            .edges
            .iter()
            .filter(|e| e.lane == e.to_lane || e.lane == e.from_lane)
            .map(|e| (e.from, e.lane))
            .collect();
        let hue = |e: &crate::Edge| if inhabited.contains(&(e.from, e.lane)) { e.lane } else { e.from_lane };
        let parent = |row: u32| if row < len { row } else { Line::NOT_LOADED };
        layout.edges.iter().map(|e| (e.to, parent(e.from), e.lane, hue(e))).collect()
    }

    fn lines(model: &GraphModel, rows: std::ops::Range<u32>) -> Vec<(u32, u32, u32, u32)> {
        model.lines(rows).map(|line| (line.child, line.parent, line.lane, line.hue)).collect()
    }

    fn check(model: &GraphModel, commits: &[GraphCommit], spine: u32) {
        let layout = assign_lanes(&commits[..model.len() as usize], spine as usize);
        let lanes: Vec<_> = (0..model.len()).map(|row| model.lane(row).unwrap()).collect();
        assert_eq!(lanes, layout.positions);
        assert_eq!(lines(model, 0..model.len()), web_lines(&layout));
    }

    #[test]
    fn a_thousand_histories_get_the_lanes_of_the_feed() {
        let mut rng = Rng(0x6c616e65);
        for round in 0..1000 {
            let len = 1 + rng.below(90);
            let commits = random_history_of(&mut rng, len, 1 + round % 6);
            let spine = rng.below(commits.len().min(8)) as u32;
            let mut builder = ModelBuilder::new(None, None, vec![oid(spine)], []);
            let shown = rng.below(commits.len());
            for (row, commit) in commits.iter().enumerate() {
                push(&mut builder, row as u32, &oids(&commit.parents));
                // What is there so far is what the feed gives for as many.
                if row == shown || row + 1 == commits.len() {
                    check(&builder.model(false), &commits, spine);
                }
            }
        }
    }

    #[test]
    fn models_of_long_histories_agree_with_the_feed_and_never_change() {
        let mut rng = Rng(0x6c6f6e67);
        for _ in 0..4 {
            let commits = random_history(&mut rng, 2600);
            let mut builder = ModelBuilder::new(None, None, vec![oid(3)], []);
            let mut models = Vec::new();
            for (row, commit) in commits.iter().enumerate() {
                push(&mut builder, row as u32, &oids(&commit.parents));
                if [1, 511, 512, 513, 1024, 1700, 2600].contains(&(row + 1)) {
                    models.push(builder.model(false));
                }
            }
            // Checked last, when all that followed would have changed them.
            for model in &models {
                check(model, &commits, 3);
                let all = lines(model, 0..model.len());
                for _ in 0..20 {
                    let start = rng.below(model.len() as usize) as u32;
                    let rows = start..(start + 1 + rng.below(700) as u32).min(model.len());
                    let touching = all.iter().filter(|line| line.0 < rows.end && line.1 >= rows.start);
                    assert_eq!(lines(model, rows.clone()), touching.copied().collect::<Vec<_>>());
                }
            }
            assert!(models.windows(2).all(|pair| pair[0].revision != pair[1].revision));
        }
    }

    #[test]
    fn a_commit_is_what_git_said_and_is_found_by_its_id() {
        let commits = random_history(&mut Rng(11), 1300);
        let model = build(&commits, 0).finish(true);
        for (row, expected) in (0..).zip(&commits) {
            let commit = model.commit(row).unwrap();
            assert_eq!((commit.oid, commit.time), (oid(row), 1_700_000_000 - i64::from(row)));
            assert_eq!(commit.subject, format!("Commit {row}"));
            let name = if row % 3 == 0 { "Ann" } else { "Bo" };
            assert_eq!((&*commit.author.name, commit.author_id), (name, u32::from(row % 3 != 0)));
            assert_eq!(model.row_of(&oid(row)), Some(row));
            assert_eq!(model.parents(row), oids(&expected.parents));
        }
        assert!(model.commit(1300).is_none() && model.row_of(&oid(1300)).is_none());
        assert!(model.parents(1300).is_empty() && model.complete);
    }

    #[test]
    fn parents_that_are_not_loaded_keep_their_id() {
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        push(&mut builder, 0, &oids(&[7, 1, 9]));
        push(&mut builder, 1, &oids(&[7]));
        let model = builder.finish(false);
        assert_eq!(model.parents(0), oids(&[7, 1, 9]));
        assert_eq!(model.parents(1), oids(&[7]));
        assert!(!model.complete);
        assert_eq!(lines(&model, 1..2).len(), 4, "all of them pass or leave the last row");
    }

    #[test]
    fn an_octopus_has_a_line_to_each_parent() {
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        let parents: Vec<u32> = (1..=40).collect();
        push(&mut builder, 0, &oids(&parents));
        for row in 1..=40 {
            push(&mut builder, row, &oids(&[41]));
        }
        push(&mut builder, 41, &[]);
        let model = builder.finish(true);
        assert_eq!(model.parents(0), oids(&parents));
        let lanes: Vec<_> = (0..42).map(|row| model.lane(row).unwrap()).collect();
        let expected: Vec<_> = [0].into_iter().chain(0..40).chain([0]).collect();
        assert_eq!(lanes, expected);
        assert_eq!(model.lanes_for(0), 40);
    }

    #[test]
    fn the_same_parent_twice_does_no_harm() {
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        push(&mut builder, 0, &oids(&[1, 1]));
        push(&mut builder, 1, &[]);
        assert_eq!(lines(&builder.finish(true), 0..2), [(0, 1, 0, 0), (0, 1, 0, 0)]);
    }

    /// Git never does this, but a window must not end over it.
    #[test]
    fn a_parent_before_its_child_is_a_link_without_a_line() {
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        push(&mut builder, 0, &oids(&[2]));
        push(&mut builder, 1, &oids(&[0, 2]));
        push(&mut builder, 2, &[]);
        let model = builder.finish(true);
        assert_eq!(lines(&model, 0..3), [(0, 2, 0, 0), (1, 2, 0, 0)]);
        assert_eq!(model.parents(1), oids(&[0, 2]));
    }

    #[test]
    fn a_line_without_commits_has_the_colour_of_the_line_it_leads_to() {
        // Commit 1 merges 3 and goes round 2, which is newer, in lane 2.
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        push(&mut builder, 0, &oids(&[2]));
        push(&mut builder, 1, &oids(&[4, 3]));
        push(&mut builder, 2, &oids(&[3]));
        let open = builder.model(false);
        assert_eq!(lines(&open, 1..2)[2], (1, Line::NOT_LOADED, 2, 2), "its own until the parent is known");
        push(&mut builder, 3, &oids(&[4]));
        push(&mut builder, 4, &[]);
        let model = builder.finish(true);
        assert_eq!(lines(&model, 1..2)[1..], [(1, 4, 1, 1), (1, 3, 2, 0)]);
    }

    #[test]
    fn head_far_down_keeps_lane_zero_from_the_start() {
        const HEAD: u32 = 50_000;
        let mut builder = ModelBuilder::new(Some(oid(HEAD)), Some("main"), vec![oid(HEAD)], []);
        let mut early = None;
        for row in 0..HEAD + 100 {
            // Another branch above HEAD that starts right below it.
            let parent = if row == HEAD - 1 { HEAD + 1 } else { row + 1 };
            push(&mut builder, row, &oids(&[parent]));
            if row == 600 {
                early = Some(builder.model(false));
            }
        }
        let (early, model) = (early.unwrap(), builder.finish(false));
        assert_eq!((early.head_row, model.head_row), (None, Some(HEAD)));
        for row in [0, 600, HEAD - 1, HEAD, HEAD + 1, HEAD + 99] {
            assert_eq!(model.lane(row), Some(u32::from(row < HEAD)), "row {row}");
        }
        // Nothing moves when it is reached.
        assert_eq!(early.lane(600), Some(1));
        assert_eq!((early.lanes_for(0), model.lanes_for(0)), (2, 2));
    }

    #[test]
    fn the_first_of_several_starts_takes_lane_zero() {
        let mut builder = ModelBuilder::new(None, None, oids(&[3, 1]), []);
        push(&mut builder, 0, &oids(&[2, 3]));
        push(&mut builder, 1, &oids(&[4]));
        push(&mut builder, 2, &oids(&[4]));
        push(&mut builder, 3, &oids(&[4]));
        push(&mut builder, 4, &[]);
        let model = builder.finish(true);
        assert_eq!((0..5).map(|row| model.lane(row).unwrap()).collect::<Vec<_>>(), [1, 0, 1, 2, 0]);
    }

    #[test]
    fn labels_are_kept_in_both_orders() {
        let label = |kind, name: &str| Ref { kind, name: name.into() };
        let refs = [
            (oid(1), label(RefKind::Tag, "v1")),
            (oid(1), label(RefKind::Branch, "topic")),
            (oid(1), label(RefKind::Remote, "origin/main")),
            (oid(1), label(RefKind::Branch, "main")),
            (oid(1), label(RefKind::Branch, "a")),
            (oid(0), label(RefKind::Remote, "origin/x")),
            (oid(99), label(RefKind::Branch, "hidden")),
        ];
        let model = |branch| {
            let mut builder = ModelBuilder::new(Some(oid(1)), branch, vec![oid(1)], refs.clone());
            push(&mut builder, 0, &oids(&[1]));
            push(&mut builder, 1, &oids(&[2]));
            push(&mut builder, 2, &[]);
            builder.finish(true)
        };
        let names = |refs: &Refs| refs.shown().map(|r| r.name.to_string()).collect::<Vec<_>>();
        let attached = model(Some("main"));
        let head = attached.refs(1).unwrap();
        assert_eq!(names(head), ["main", "a", "topic", "origin/main", "v1"]);
        assert_eq!(head.current().map(|r| &*r.name), Some("main"));
        assert_eq!(head.drop_target().map(|r| &*r.name), Some("a"));
        assert_eq!(attached.refs(0).unwrap().drop_target(), None);
        assert!(attached.refs(2).is_none());
        let detached = model(None);
        assert_eq!(names(detached.refs(1).unwrap()), ["a", "main", "topic", "origin/main", "v1"]);
        assert_eq!(detached.refs(1).unwrap().current(), None);
    }

    #[test]
    fn texts_stay_on_one_line() {
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        let long = "é".repeat(20_000);
        for (row, subject) in
            ["a\tb\r\nc\u{85}d\u{2028}e\u{7f}", "", &long, "日本 \u{FFFD}"].into_iter().enumerate()
        {
            let oid = oid(row as u32);
            builder.push(&NewCommit {
                oid,
                parents: &[],
                author_name: "A\nB",
                author_email: "",
                time: 0,
                subject,
            });
        }
        let model = builder.finish(true);
        let subjects: Vec<_> = (0..4).map(|row| model.commit(row).unwrap().subject).collect();
        assert_eq!(subjects, ["a b  c d e ", "", &long, "日本 \u{FFFD}"]);
        assert_eq!(&*model.commit(0).unwrap().author.name, "A B");
    }

    #[test]
    fn long_ids_are_read_and_printed() {
        let text = "0123456789abcdef".repeat(4);
        let long = Oid::from_hex(&text).unwrap();
        assert_eq!((long.to_string(), long.as_bytes().len()), (text.clone(), 32));
        for wrong in ["", "012", &text[..63], &"g".repeat(40), &format!("{}é", &text[..38])] {
            assert_eq!(Oid::from_hex(wrong), None, "{wrong}");
        }
        // The same start, in one repository.
        let id = |end: char| Oid::from_hex(&(text[..63].to_string() + &end.to_string())).unwrap();
        let mut builder = ModelBuilder::new(None, None, vec![], []);
        for (row, end) in "0123".chars().enumerate() {
            let parents: Vec<_> = "0123".chars().nth(row + 1).map(id).into_iter().collect();
            builder.push(&NewCommit {
                oid: id(end),
                parents: &parents,
                author_name: "",
                author_email: "",
                time: 0,
                subject: "",
            });
        }
        let model = builder.finish(true);
        let rows: Vec<_> = "01234".chars().map(|end| model.row_of(&id(end))).collect();
        assert_eq!(rows, [Some(0), Some(1), Some(2), Some(3), None]);
        assert_eq!(model.parents(0), [id('1')]);
    }

    /// Wide long ago, narrow today.
    #[test]
    fn lanes_are_counted_in_the_steps_of_the_web_interface() {
        let mut commits: Vec<GraphCommit> = (1..700).map(|n| GraphCommit { parents: vec![n] }).collect();
        commits.extend((0..30).map(|_| GraphCommit { parents: vec![800] }));
        commits.extend((730..3000).map(|n| GraphCommit { parents: vec![n] }));
        let model = build(&commits, 0).finish(false);
        let feed = |rows: usize| {
            let layout = assign_lanes(&commits[..rows], 0);
            let lanes = layout.positions.iter().copied().chain(layout.edges.iter().map(|e| e.lane));
            lanes.max().unwrap() + 1
        };
        for (reached, loaded) in [(0, 500), (499, 500), (500, 1000), (1000, 2000), (2500, 2999)] {
            assert_eq!(model.lanes_for(reached), feed(loaded), "{reached}");
        }
        assert_eq!(model.lanes_for(u32::MAX), feed(2999));
        assert_eq!(GraphModel::default().lanes_for(0), 1);
    }

    #[test]
    fn a_million_commits_are_no_different() {
        const COMMITS: u32 = 1_000_000;
        let mut builder = ModelBuilder::new(None, None, vec![oid(0)], []);
        let mut parents = Vec::new();
        for row in 0..COMMITS {
            parents.clear();
            // A side branch of ten commits next to every twenty.
            let ahead = match row % 20 {
                0 => &[1, 10][..],
                9 | 19 if row % 20 == 9 => &[11],
                _ => &[1],
            };
            parents.extend(ahead.iter().map(|n| row + n).filter(|&n| n < COMMITS).map(oid));
            push(&mut builder, row, &parents);
        }
        let model = builder.finish(true);
        assert_eq!((model.len(), model.unloaded.len()), (COMMITS, 0));
        for row in [0, 1, 499_999, 777_777, COMMITS - 1] {
            assert_eq!(model.commit(row).unwrap().subject, format!("Commit {row}"));
            assert_eq!(model.row_of(&oid(row)), Some(row));
        }
        assert_eq!(model.lanes_for(COMMITS), model.lanes_for(0));
        assert!(model.index.len() < 21, "{}", model.index.len());
        assert!(lines(&model, COMMITS - 40..COMMITS).len() < 60);
    }

    #[test]
    fn handing_out_a_model_copies_no_commits() {
        let commits = random_history(&mut Rng(5), 1500);
        let builder = build(&commits, 0);
        let (one, two) = (builder.model(false), builder.model(false));
        let same: HashMap<_, _> = one.chunks.iter().map(|c| Arc::as_ptr(&c.rows)).zip(0..).collect();
        let shared = two.chunks.iter().filter(|c| same.contains_key(&Arc::as_ptr(&c.rows))).count();
        assert_eq!((one.chunks.len(), shared), (3, 2), "only the chunk being filled is copied");
    }
}
