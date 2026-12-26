//! Which lines of code belong together, as far as their first letters tell: a
//! line has all lines below it that are moved in further. Folding, the lines
//! that stay at the top, guides and names all go by this.
//!
//! The rules are those of Monaco (`indentRangeProvider.js` and
//! `guidesTextModelPart.js`). See `crates/gud-diff/LICENSE-monaco.txt`.

use std::ops::Range;

/// A line with nothing but blanks has no indentation of its own.
const BLANK: u32 = u32::MAX;
/// No block around this one.
const NONE: u32 = u32::MAX;

/// A line and those that belong to it. Lines count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// The line above what belongs to it, which stays when it is folded.
    pub first: u32,
    pub last: u32,
    /// How many blocks it is in.
    pub depth: u32,
    /// The one right around it.
    around: u32,
}

/// All blocks of a text, by their first lines, and how deep each line is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blocks {
    all: Vec<Block>,
    /// How many guides stand in front of each line.
    levels: Vec<u8>,
}

/// How far a line is moved in, in columns.
fn indent_of(line: &str, tab: u32) -> u32 {
    let mut column = 0;
    for byte in line.bytes() {
        match byte {
            b' ' => column += 1,
            b'\t' => column += tab - column % tab,
            _ => return column,
        }
    }
    BLANK
}

impl Blocks {
    /// `step` is how far the file moves its lines in, for the guides.
    /// `ends_early` is for languages without closing brackets, such as Python:
    /// the blank lines after a block are not part of it.
    pub fn new<'a>(
        lines: impl Fn(u32) -> &'a str,
        count: u32,
        tab: u32,
        step: u32,
        ends_early: bool,
    ) -> Self {
        let indents: Vec<u32> = (0..count).map(|line| indent_of(lines(line), tab.max(1))).collect();
        Self { all: blocks(&indents, ends_early), levels: levels(&indents, step.max(1), ends_early) }
    }

    pub fn all(&self) -> &[Block] {
        &self.all
    }

    pub fn get(&self, n: u32) -> Option<&Block> {
        self.all.get(n as usize)
    }

    /// The block that begins with this line.
    pub fn at(&self, line: u32) -> Option<u32> {
        self.all.binary_search_by_key(&line, |block| block.first).ok().map(|n| n as u32)
    }

    /// The innermost block that has this line, also as its first one.
    pub fn innermost(&self, line: u32) -> Option<u32> {
        let mut n = self.all.partition_point(|block| block.first <= line).checked_sub(1)? as u32;
        while self.get(n)?.last < line {
            n = self.around(n)?;
        }
        Some(n)
    }

    /// The one right around a block.
    pub fn around(&self, n: u32) -> Option<u32> {
        Some(self.get(n)?.around).filter(|&around| around != NONE)
    }

    /// The blocks that have a line, from the outermost one on.
    pub fn path(&self, line: u32) -> Vec<u32> {
        let mut path: Vec<u32> = std::iter::successors(self.innermost(line), |&n| self.around(n)).collect();
        path.reverse();
        path
    }

    /// Those that lie within a block, however deep.
    pub fn within(&self, n: u32) -> Range<u32> {
        let Some(last) = self.get(n).map(|block| block.last) else { return n..n };
        n + 1..self.all.partition_point(|block| block.first <= last) as u32
    }

    /// How many guides stand in front of a line. A blank line has those of the
    /// lines around it.
    pub fn level(&self, line: u32) -> u32 {
        self.levels.get(line as usize).copied().map_or(0, u32::from)
    }

    /// Which guide is the one of a line, counted from 1, and the lines it goes
    /// along: that of the block the line is in, begins or ends.
    pub fn guide(&self, line: u32) -> Option<(u32, Range<u32>)> {
        let level = |line: u32| self.levels.get(line as usize).copied().map_or(0, u32::from);
        let own = level(line);
        let above = line.checked_sub(1).map_or(0, level);
        let below = level(line + 1);
        let (from, own, up, down) = if below == own + 1 {
            (line + 1, below, false, true)
        } else if above == own + 1 {
            (line - 1, above, true, false)
        } else {
            (line, own, true, true)
        };
        if own == 0 {
            return None;
        }
        let start = if up {
            (0..from).rev().take_while(|&line| level(line) >= own).last().unwrap_or(from)
        } else {
            from
        };
        let end = if down {
            (from + 1..self.levels.len() as u32).take_while(|&line| level(line) >= own).last().unwrap_or(from)
        } else {
            from
        };
        Some((own, start..end + 1))
    }
}

fn blocks(indents: &[u32], ends_early: bool) -> Vec<Block> {
    struct Open {
        /// One more than the indentation; the end of the text has 0.
        indent: u64,
        /// The line that ends what is above.
        end: u32,
    }
    let count = indents.len() as u32;
    let mut all = Vec::new();
    let mut open = vec![Open { indent: 0, end: count }];
    // From below, because a block is known once the line above it is.
    for (line, &indent) in indents.iter().enumerate().rev() {
        let line = line as u32;
        if indent == BLANK {
            if let Some(last) = open.last_mut().filter(|_| ends_early) {
                last.end = line;
            }
            continue;
        }
        let indent = u64::from(indent) + 1;
        let mut is_deeper = false;
        while open.last().is_some_and(|last| last.indent > indent) {
            open.pop();
            is_deeper = true;
        }
        if let Some(last) = open.last().map(|last| last.end.saturating_sub(1)).filter(|_| is_deeper) {
            if last > line {
                all.push(Block { first: line, last, depth: 0, around: NONE });
            }
        }
        match open.last_mut().filter(|last| last.indent == indent) {
            Some(same) => same.end = line,
            None => open.push(Open { indent, end: line }),
        }
    }
    all.reverse();
    let mut path: Vec<(u32, u32)> = Vec::new();
    for (n, block) in all.iter_mut().enumerate() {
        while path.last().is_some_and(|&(_, last)| last < block.first) {
            path.pop();
        }
        block.depth = path.len() as u32;
        block.around = path.last().map_or(NONE, |&(around, _)| around);
        path.push((n as u32, block.last));
    }
    all
}

fn levels(indents: &[u32], step: u32, ends_early: bool) -> Vec<u8> {
    // For each line the next one below that is not blank.
    let mut below = vec![BLANK; indents.len()];
    let mut next = BLANK;
    for (below, &indent) in below.iter_mut().zip(indents).rev() {
        if indent != BLANK {
            next = indent;
        }
        *below = next;
    }
    let mut above = BLANK;
    let level = |(&indent, below): (&u32, u32)| {
        if indent != BLANK {
            above = indent;
            return indent.div_ceil(step).min(255) as u8;
        }
        let level = match (above, below) {
            (BLANK, _) | (_, BLANK) => 0,
            (above, below) if above < below => 1 + above / step,
            (above, below) if above == below || ends_early => below.div_ceil(step),
            (_, below) => 1 + below / step,
        };
        level.min(255) as u8
    };
    indents.iter().zip(below).map(level).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn of(text: &str, ends_early: bool) -> Blocks {
        let lines: Vec<&str> = text.lines().collect();
        Blocks::new(|line| lines[line as usize], lines.len() as u32, 4, 2, ends_early)
    }

    fn found(blocks: &Blocks) -> Vec<(u32, u32, u32)> {
        blocks.all().iter().map(|block| (block.first, block.last, block.depth)).collect()
    }

    const CODE: &str = "\
class A {
  one() {
    if (a) {
      b;

    }
  }

  two() {
    c;
  }
}
d;
";

    #[test]
    fn a_line_has_those_below_that_are_moved_in_further() {
        let blocks = of(CODE, false);
        assert_eq!(found(&blocks), [(0, 10, 0), (1, 5, 1), (2, 4, 2), (8, 9, 1)]);
        assert_eq!(found(&of("", false)), []);
        assert_eq!(found(&of("a\n\n  \nb", false)), []);
        // It goes to the end when nothing comes after it, and tabs count as they are wide.
        assert_eq!(found(&of("a\n\tb\n    c\n\td", false)), [(0, 3, 0)]);
        // The first line may be further in than the others.
        assert_eq!(found(&of("    a\n  b\n    c\nd", false)), [(1, 2, 0)]);
    }

    #[test]
    fn without_closing_brackets_blank_lines_are_between_blocks() {
        let text = "def a():\n    b\n\n    c\n\n\ndef d():\n    e\n";
        assert_eq!(found(&of(text, true)), [(0, 3, 0), (6, 7, 0)]);
        assert_eq!(found(&of(text, false)), [(0, 5, 0), (6, 7, 0)]);
    }

    #[test]
    fn the_blocks_around_a_line_are_found() {
        let blocks = of(CODE, false);
        let path = |line| {
            let path = blocks.path(line).into_iter();
            path.map(|n| blocks.get(n).unwrap().first).collect::<Vec<_>>()
        };
        assert_eq!([path(3), path(2), path(6)], [vec![0, 1, 2], vec![0, 1, 2], vec![0]]);
        assert_eq!([path(9), path(11), path(12), path(99)], [vec![0, 8], vec![], vec![], vec![]]);
        assert_eq!((blocks.at(8), blocks.at(9)), (Some(3), None));
        assert_eq!((blocks.within(0), blocks.within(1), blocks.within(3)), (1..4, 2..3, 4..4));
    }

    #[test]
    fn blank_lines_have_the_guides_around_them() {
        let levels = |text, early| of(text, early).levels;
        assert_eq!(levels(CODE, false), [0, 1, 2, 3, 3, 2, 1, 1, 1, 2, 1, 0, 0]);
        assert_eq!(levels("a\n\n  b\n\n", false), [0, 1, 1, 0]);
        assert_eq!(levels("  a\n\nb", false), [1, 1, 0]);
        assert_eq!(levels("  a\n\nb", true), [1, 0, 0]);
    }

    #[test]
    fn a_line_has_the_guide_of_its_block() {
        let blocks = of(CODE, false);
        let guide = |line| blocks.guide(line);
        assert_eq!(guide(3), Some((3, 3..5)), "within");
        assert_eq!(guide(2), Some((3, 3..5)), "the line that begins it");
        assert_eq!(guide(5), Some((3, 3..5)), "the one that ends it");
        assert_eq!(guide(9), Some((2, 9..10)));
        assert_eq!(guide(7), Some((1, 1..11)), "between two blocks");
        assert_eq!((guide(12), guide(99)), (None, None));
    }

    #[test]
    fn a_long_file_takes_no_time() {
        let line = |n: u32| ["fn a() {", "    if b {", "        c", "    }", "}"][n as usize % 5];
        let start = std::time::Instant::now();
        let blocks = Blocks::new(line, 1_000_000, 4, 4, false);
        assert_eq!(blocks.all().len(), 400_000);
        assert!(start.elapsed().as_secs() < 5);
        // Deeper with every line.
        let deep: Vec<String> = (0..5000).map(|n| " ".repeat(n) + "x").collect();
        let blocks = Blocks::new(|n| &deep[n as usize], 5000, 4, 4, false);
        assert_eq!((blocks.all().len(), blocks.path(4999).len()), (4999, 4999));
    }
}
