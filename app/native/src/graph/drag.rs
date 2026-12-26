//! What a label is while it is dragged, and what one is dropped on. The labels
//! are no elements, so the one that the mouse is on gets one laid over it.

use gud_graph::model::RefKind;
use gud_graph::GraphModel;

use super::rows::Chip;
use crate::app::Grip;

/// None for what stays where it is: a tag, or HEAD without a branch.
pub fn grip(kind: Option<RefKind>, name: &str) -> Option<Grip> {
    match kind? {
        RefKind::Branch => Some(Grip::Branch(name.to_owned())),
        RefKind::Remote => Some(Grip::RemoteBranch(name.to_owned())),
        RefKind::Tag => None,
    }
}

/// What a label is dropped on: the one that is there, or the first branch of
/// the commit, or nothing but the commit.
pub fn target(model: &GraphModel, row: u32, chip: Option<&Chip>) -> Grip {
    let first = || model.refs(row)?.drop_target().and_then(|first| grip(Some(first.kind), &first.name));
    chip.and_then(|chip| grip(chip.kind, &chip.name)).or_else(first).unwrap_or(Grip::Commit)
}

#[cfg(test)]
mod tests {
    use gpui::{px, ShapedLine};

    use super::super::made_up::history;
    use super::*;

    fn chip(kind: Option<RefKind>, name: &str) -> Chip {
        Chip {
            kind,
            name: name.to_owned().into(),
            is_current: false,
            is_cut: false,
            left: px(0.),
            width: px(0.),
            pad: px(0.),
            text: ShapedLine::default(),
        }
    }

    #[test]
    fn a_drop_is_for_the_label_there_or_the_first_branch_of_the_commit() {
        let model = history(&[
            ("a", "", &[(RefKind::Tag, "v1"), (RefKind::Branch, "zebra"), (RefKind::Branch, "apple")]),
            ("b", "", &[(RefKind::Remote, "origin/main")]),
        ]);
        let tag = chip(Some(RefKind::Tag), "v1");
        let remote = chip(Some(RefKind::Remote), "origin/main");
        assert_eq!(target(&model, 0, None), Grip::Branch("apple".into()));
        assert_eq!(target(&model, 0, Some(&tag)), Grip::Branch("apple".into()));
        assert_eq!(target(&model, 1, Some(&remote)), Grip::RemoteBranch("origin/main".into()));
        assert_eq!(target(&model, 1, None), Grip::Commit);
    }
}
