//! Lane assignment for the commit graph.
//!
//! Input is a `git log`-style list: newest commit first, children before
//! parents (every parent index is strictly greater than the child's index).
//!
//! One pass from newest to oldest keeps, for every lane, the commit it is
//! waiting for. Between a child and its parent an edge runs down exactly one
//! lane, so two unrelated lines never share a column:
//! - the first-parent chain of the checked-out branch (the "spine") owns
//!   lane 0;
//! - any other commit takes the leftmost lane waiting for it, or the leftmost
//!   free lane when it is a branch tip;
//! - a commit's lane goes on to its first parent; every further parent of a
//!   merge joins a lane already waiting for it, or gets a free one.
//!
//! A lane is free again once the commit it waited for is reached. That needs
//! no merge commit, so squash-merged and abandoned branches give their lane
//! back too, and the graph is only as wide as the lines that really run side
//! by side.

use serde::Serialize;

/// A commit in topological order (index = row in the log list).
#[derive(Debug, Clone)]
pub struct GraphCommit {
    /// Indices of parent commits; must be > this commit's index. An index
    /// past the end of the list stands for a parent that is not loaded: its
    /// line runs off the bottom. Loading more commits then moves nothing.
    pub parents: Vec<u32>,
}

/// One parent→child edge. Straight continuations are included so renderers
/// can draw uniform edges.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Edge {
    pub from: u32,
    pub from_lane: u32,
    pub to: u32,
    pub to_lane: u32,
    /// The lane the line runs down between the two rows.
    pub lane: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaneLayout {
    /// `positions[i]` = lane assigned to commit `i`.
    pub positions: Vec<u32>,
    /// All parent→child edges, in commit order.
    pub edges: Vec<Edge>,
}

/// Lanes by what they wait for; `None` = free.
struct Lanes(Vec<Option<u32>>);

impl Lanes {
    /// Leftmost lane waiting for `commit`.
    fn waiting_for(&self, commit: u32) -> Option<usize> {
        self.0.iter().position(|&slot| slot == Some(commit))
    }
    /// Give `commit` the leftmost free lane. Lane 0 belongs to the spine.
    fn open(&mut self, commit: u32) -> usize {
        let lane = (1..self.0.len()).find(|&lane| self.0[lane].is_none()).unwrap_or(self.0.len());
        if lane == self.0.len() {
            self.0.push(None);
        }
        self.0[lane] = Some(commit);
        lane
    }
}

/// Assign lanes to a topologically ordered commit list. `spine` is the row
/// where the first-parent chain in lane 0 starts.
pub fn assign_lanes(commits: &[GraphCommit], spine: usize) -> LaneLayout {
    let n = commits.len();
    let mut positions = vec![0u32; n];
    let mut edges = Vec::new();
    if n == 0 {
        return LaneLayout { positions, edges };
    }

    let mut lanes = Lanes(vec![Some(spine as u32)]);
    for (i, commit) in commits.iter().enumerate() {
        let row = i as u32;
        let lane = lanes.waiting_for(row).unwrap_or_else(|| lanes.open(row));
        positions[i] = lane as u32;
        // Every line that waited for this commit ends here.
        for (index, slot) in lanes.0.iter_mut().enumerate() {
            if *slot == Some(row) {
                *slot = if index == lane { commit.parents.first().copied() } else { None };
            }
        }
        for (nth, &parent) in commit.parents.iter().enumerate() {
            assert!(parent > row, "commit {i} has parent {parent} which is not later in topological order");
            let line =
                if nth == 0 { lane } else { lanes.waiting_for(parent).unwrap_or_else(|| lanes.open(parent)) };
            edges.push(Edge {
                from: parent,
                from_lane: line as u32,
                to: row,
                to_lane: lane as u32,
                lane: line as u32,
            });
        }
    }
    for edge in &mut edges {
        // A parent that is not loaded has no lane; its line stays in its own.
        if let Some(&lane) = positions.get(edge.from as usize) {
            edge.from_lane = lane;
        }
    }
    LaneLayout { positions, edges }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(parents: &[u32]) -> GraphCommit {
        GraphCommit { parents: parents.to_vec() }
    }
    fn positions(commits: &[GraphCommit]) -> Vec<u32> {
        assign_lanes(commits, 0).positions
    }
    /// (from_lane, lane, to_lane) of the edge between two rows.
    fn edge(layout: &LaneLayout, to: u32, from: u32) -> (u32, u32, u32) {
        let e = layout.edges.iter().find(|e| e.to == to && e.from == from).unwrap();
        (e.from_lane, e.lane, e.to_lane)
    }

    #[test]
    fn linear_history_is_one_lane() {
        let layout = assign_lanes(&[c(&[1]), c(&[2]), c(&[])], 0);
        assert_eq!(layout.positions, [0, 0, 0]);
        assert_eq!(layout.edges.len(), 2);
        assert!(layout.edges.iter().all(|e| (e.from_lane, e.lane, e.to_lane) == (0, 0, 0)));
    }

    #[test]
    fn merged_branch_runs_in_its_own_lane() {
        // m merges b into a's line; both start at r: [m, a, b, r]
        let layout = assign_lanes(&[c(&[1, 2]), c(&[3]), c(&[3]), c(&[])], 0);
        assert_eq!(layout.positions, [0, 0, 1, 0]);
        // Leaves the merge at once, passes a in lane 1, and ends at r.
        assert_eq!(edge(&layout, 0, 2), (1, 1, 0));
        assert_eq!(edge(&layout, 2, 3), (0, 1, 1));
        assert_eq!(edge(&layout, 1, 3), (0, 0, 0));
    }

    #[test]
    fn separate_roots_get_separate_lanes() {
        assert_eq!(positions(&[c(&[1, 2]), c(&[]), c(&[])]), [0, 0, 1]);
        // The second history starts after the first has ended.
        assert_eq!(positions(&[c(&[]), c(&[2]), c(&[])]), [0, 1, 1]);
    }

    #[test]
    fn unmerged_branches_give_their_lane_back() {
        // Tips b1 and b2 fork from different spine commits and are never
        // merged (squash merges look like this): [b1, s1, b2, s2, s3]
        assert_eq!(assign_lanes(&[c(&[1]), c(&[3]), c(&[3]), c(&[4]), c(&[])], 1).positions, [1, 0, 1, 0, 0]);
    }

    #[test]
    fn branches_from_one_commit_sit_side_by_side() {
        // Three tips on r, next to the spine: [s, a2, a1, b, r]
        let layout = assign_lanes(&[c(&[4]), c(&[2]), c(&[4]), c(&[4]), c(&[])], 0);
        assert_eq!(layout.positions, [0, 1, 1, 2, 0]);
    }

    #[test]
    fn merging_the_main_line_joins_it() {
        // f merges the spine's next commit s1: [s2, f, s1, r]
        let layout = assign_lanes(&[c(&[2]), c(&[3, 2]), c(&[3]), c(&[])], 0);
        assert_eq!(layout.positions, [0, 1, 0, 0]);
        assert_eq!(edge(&layout, 1, 2), (0, 0, 1));
        // An older spine commit needs a line of its own, or it would look
        // as if s1 had been merged: [s2, f, s1, r] with f merging r.
        let layout = assign_lanes(&[c(&[2]), c(&[4, 3]), c(&[3]), c(&[4]), c(&[])], 0);
        assert_eq!(edge(&layout, 1, 3), (0, 2, 1));
    }

    #[test]
    fn lane_zero_waits_for_the_spine() {
        // Newer commits of another branch are on top: [x2, x1, head, r]
        let layout = assign_lanes(&[c(&[1]), c(&[3]), c(&[3]), c(&[])], 2);
        assert_eq!(layout.positions, [1, 1, 0, 0]);
    }

    #[test]
    fn empty_history() {
        let layout = assign_lanes(&[], 0);
        assert!(layout.positions.is_empty() && layout.edges.is_empty());
    }

    /// Deterministic LCG for reproducible "random" DAGs.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    fn random_history(rng: &mut Rng, n: usize) -> Vec<GraphCommit> {
        (0..n)
            .map(|i| {
                let mut parents: Vec<u32> = Vec::new();
                for _ in 0..1 + rng.next() % 3 {
                    if i + 1 < n {
                        // Mostly close by, as in real histories.
                        let span = if rng.next().is_multiple_of(4) { n - i - 1 } else { (n - i - 1).min(6) };
                        let parent = (i as u64 + 1 + rng.next() % span as u64) as u32;
                        if !parents.contains(&parent) {
                            parents.push(parent);
                        }
                    }
                }
                c(&parents)
            })
            .collect()
    }

    #[test]
    fn lines_never_cover_commits_or_each_other() {
        let mut rng = Rng(0x6d696e6f);
        for _ in 0..40 {
            let commits = random_history(&mut rng, 80);
            let spine = (rng.next() % 5) as usize;
            let layout = assign_lanes(&commits, spine);
            assert_eq!(layout.edges.len(), commits.iter().map(|c| c.parents.len()).sum::<usize>());
            assert_eq!(layout.positions[spine], 0);
            for e in &layout.edges {
                for row in e.to + 1..e.from {
                    assert_ne!(
                        layout.positions[row as usize], e.lane,
                        "line {e:?} runs through commit {row}"
                    );
                }
                // Lines share a lane only on the way to the same commit.
                for other in &layout.edges {
                    let overlap = e.to.max(other.to) < e.from.min(other.from);
                    assert!(
                        !(overlap && e.lane == other.lane && e.from != other.from),
                        "{e:?} covers {other:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn loading_more_commits_moves_nothing() {
        let all = random_history(&mut Rng(7), 120);
        let whole = assign_lanes(&all, 0);
        let page = assign_lanes(&all[..50], 0);
        assert_eq!(page.positions, whole.positions[..50]);
        for (a, b) in page.edges.iter().zip(&whole.edges) {
            assert_eq!((a.to, a.from, a.lane), (b.to, b.from, b.lane));
        }
    }
}
