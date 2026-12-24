//! What has to be remembered between two lines.

use std::sync::Arc;

use crate::json::Json;
use crate::languages::LanguageId;

/// How deep rules may nest. Monaco stops at 100 for some and never for others;
/// a file that goes deeper than this was not written by anybody.
const MAX_DEPTH: u32 = 1000;
/// For the names of all nested states together. Parts of the text can be in
/// them, such as the word that ends a here-document.
const MAX_NAMES: u32 = 16 * 1024;

/// Where a line leaves off, for the next one to go on. The default is the
/// beginning of a file. Cheap to copy; a few kilobytes at most.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State(pub(crate) Option<Arc<Resume>>);

#[derive(Debug, PartialEq)]
pub(crate) struct Resume {
    pub language: LanguageId,
    pub at: At,
}

#[derive(Debug, PartialEq)]
pub(crate) enum At {
    Rules { stack: Stack, embedded: Option<Embedded> },
    Json(Json),
}

/// Another language inside, such as a script in a page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Embedded {
    /// `None` for one without colours.
    pub language: Option<LanguageId>,
    pub state: State,
}

/// The states of a grammar that are open, the current one on top.
#[derive(Clone, Debug)]
pub(crate) struct Stack(Arc<Frame>);

#[derive(Debug)]
struct Frame {
    /// With its parts, such as `string.double`.
    name: Arc<str>,
    /// Which rules it has in the grammar.
    rules: usize,
    below: Option<Stack>,
    depth: u32,
    names: u32,
}

impl Stack {
    pub fn new(name: Arc<str>, rules: usize) -> Stack {
        let names = u32::try_from(name.len()).unwrap_or(u32::MAX);
        Stack(Arc::new(Frame { name, rules, below: None, depth: 1, names }))
    }

    pub fn name(&self) -> &Arc<str> {
        &self.0.name
    }

    pub fn rules(&self) -> usize {
        self.0.rules
    }

    pub fn depth(&self) -> u32 {
        self.0.depth
    }

    fn on(below: Option<Stack>, name: Arc<str>, rules: usize) -> Option<Stack> {
        let (depth, names) = below.as_ref().map_or((0, 0), |stack| (stack.0.depth, stack.0.names));
        let names = names.saturating_add(u32::try_from(name.len()).unwrap_or(u32::MAX));
        let fits = depth < MAX_DEPTH && names <= MAX_NAMES;
        fits.then(|| Stack(Arc::new(Frame { name, rules, below, depth: depth + 1, names })))
    }

    /// `None` when it would get too deep.
    pub fn push(&self, name: Arc<str>, rules: usize) -> Option<Stack> {
        Stack::on(Some(self.clone()), name, rules)
    }

    /// Another state in the place of the current one.
    pub fn switch(&self, name: Arc<str>, rules: usize) -> Option<Stack> {
        Stack::on(self.0.below.clone(), name, rules)
    }

    /// `None` at the lowest.
    pub fn pop(&self) -> Option<Stack> {
        self.0.below.clone()
    }

    pub fn lowest(&self) -> Stack {
        let mut stack = self;
        while let Some(below) = &stack.0.below {
            stack = below;
        }
        stack.clone()
    }
}

impl PartialEq for Stack {
    fn eq(&self, other: &Stack) -> bool {
        let (mut a, mut b) = (self, other);
        loop {
            if Arc::ptr_eq(&a.0, &b.0) {
                return true;
            }
            if a.0.depth != b.0.depth || a.0.name != b.0.name {
                return false;
            }
            match (&a.0.below, &b.0.below) {
                (Some(below_a), Some(below_b)) => (a, b) = (below_a, below_b),
                (None, None) => return true,
                _ => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_with_the_same_states_are_equal() {
        let base = Stack::new("root".into(), 0);
        let one = base.push("a".into(), 1).unwrap();
        assert_eq!(one, base.push("a".into(), 1).unwrap());
        assert_ne!(one, base.push("b".into(), 1).unwrap());
        assert_ne!(one, base);
        assert_eq!(one.switch("b".into(), 2).unwrap(), base.push("b".into(), 2).unwrap());
        assert_eq!(one.pop().unwrap(), base);
        assert_eq!(one.push("c".into(), 3).unwrap().lowest(), base);
        assert!(base.pop().is_none());
    }

    #[test]
    fn a_stack_does_not_grow_without_end() {
        let mut stack = Stack::new("root".into(), 0);
        while let Some(deeper) = stack.push("a".into(), 0) {
            stack = deeper;
        }
        assert_eq!(stack.depth(), MAX_DEPTH);
        assert_eq!(stack.clone(), stack);
        let long: Arc<str> = "x".repeat(MAX_NAMES as usize / 2 - 2).into();
        let base = Stack::new("root".into(), 0);
        let two = base.push(long.clone(), 0).unwrap().push(long.clone(), 0).unwrap();
        assert!(two.push(long.clone(), 0).is_none());
        assert!(two.switch(long, 0).is_some());
    }
}
