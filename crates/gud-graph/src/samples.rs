//! Made-up histories for tests.

use crate::layout::GraphCommit;
use crate::model::Oid;

/// Deterministic LCG for reproducible "random" DAGs.
pub(crate) struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    pub fn below(&mut self, end: usize) -> usize {
        (self.next() % end.max(1) as u64) as usize
    }
}

/// Up to `most` parents for each commit but the last.
pub(crate) fn random_history_of(rng: &mut Rng, n: usize, most: usize) -> Vec<GraphCommit> {
    (0..n)
        .map(|i| {
            let mut parents: Vec<u32> = Vec::new();
            for _ in 0..1 + rng.below(most) {
                if i + 1 < n {
                    // Mostly close by, as in real histories.
                    let span = if rng.next().is_multiple_of(4) { n - i - 1 } else { (n - i - 1).min(6) };
                    let parent = (i + 1 + rng.below(span)) as u32;
                    if !parents.contains(&parent) {
                        parents.push(parent);
                    }
                }
            }
            GraphCommit { parents }
        })
        .collect()
}

pub(crate) fn random_history(rng: &mut Rng, n: usize) -> Vec<GraphCommit> {
    random_history_of(rng, n, 3)
}

/// The id of a made-up commit; as spread out as real ones.
pub(crate) fn oid(n: u32) -> Oid {
    let mixed = u64::from(n + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    Oid::from_hex(&format!("{mixed:016x}{n:024x}")).unwrap()
}
