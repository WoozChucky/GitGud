//! A label that is taken to another commit. GPUI has a way of its own to drag
//! things, but that is for elements, and the labels are none.

use gpui::{Pixels, Point, SharedString, Subscription};
use gud_graph::model::RefKind;
use gud_graph::{GraphModel, Oid};
use gud_ui_core::menus::End;

use super::rows::Chip;

/// So far the mouse goes, right or left and up or down together, before a
/// press on a label is taken for more than that.
const START: f32 = 5.;

/// A label, and the commit it is at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub oid: Oid,
    pub kind: RefKind,
    pub name: SharedString,
}

impl Label {
    /// None for what stays where it is: a tag, or HEAD without a branch.
    pub fn of(chip: &Chip, oid: Oid) -> Option<Self> {
        let kind = chip.kind.filter(|kind| *kind != RefKind::Tag)?;
        Some(Self { oid, kind, name: chip.name.clone() })
    }

    pub fn end(&self) -> End<'_> {
        end(self.kind, &self.name)
    }
}

fn end(kind: RefKind, name: &str) -> End<'_> {
    match kind {
        RefKind::Remote => End::RemoteBranch(name),
        RefKind::Branch | RefKind::Tag => End::Branch(name),
    }
}

/// What a label is dropped on: the one that is there, or the first branch of
/// the commit, or nothing but the commit.
pub fn target<'a>(model: &'a GraphModel, row: u32, chip: Option<&'a Chip>) -> End<'a> {
    let chip = chip.and_then(|chip| Some((chip.kind?, chip.name.as_ref())));
    if let Some((kind, name)) = chip.filter(|(kind, _)| *kind != RefKind::Tag) {
        return end(kind, name);
    }
    let first = model.refs(row).and_then(|refs| refs.drop_target());
    first.map_or(End::Commit, |r| end(r.kind, &r.name))
}

/// From the press on a label until the button is let go.
pub struct Drag {
    pub label: Label,
    from: Point<Pixels>,
    /// Where the mouse is, once it went far enough.
    at: Option<Point<Pixels>>,
    /// Escape ends it, whatever has the focus.
    _escape: Option<Subscription>,
}

impl Drag {
    pub fn new(label: Label, from: Point<Pixels>, escape: Option<Subscription>) -> Self {
        Self { label, from, at: None, _escape: escape }
    }

    /// Whether anything looks different now.
    pub fn move_to(&mut self, at: Point<Pixels>) -> bool {
        let moved = at - self.from;
        if self.at.is_none() && f32::from(moved.x).abs() + f32::from(moved.y).abs() < START {
            return false;
        }
        self.at.replace(at) != Some(at)
    }

    /// Where the label is shown. None while it is still a press.
    pub fn at(&self) -> Option<Point<Pixels>> {
        self.at
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px, ShapedLine};

    use super::super::made_up::{history, oid};
    use super::*;

    fn chip(kind: Option<RefKind>, name: &str) -> Chip {
        Chip {
            kind,
            name: name.to_owned().into(),
            is_current: false,
            is_cut: false,
            left: px(0.),
            width: px(0.),
            text: ShapedLine::default(),
        }
    }

    #[test]
    fn a_press_becomes_a_drag_after_five_pixels() {
        let label = Label::of(&chip(Some(RefKind::Branch), "main"), oid(1)).unwrap();
        let mut drag = Drag::new(label, point(px(10.), px(10.)), None);
        assert!(!drag.move_to(point(px(12.), px(8.))));
        assert_eq!(drag.at(), None);
        assert!(drag.move_to(point(px(13.), px(8.))));
        assert_eq!(drag.at(), Some(point(px(13.), px(8.))));
        assert!(!drag.move_to(point(px(13.), px(8.))), "it did not move");
        assert!(drag.move_to(point(px(10.), px(10.))), "back at the start it is still a drag");
    }

    #[test]
    fn tags_and_a_detached_head_stay_where_they_are() {
        assert!(Label::of(&chip(Some(RefKind::Tag), "v1"), oid(1)).is_none());
        assert!(Label::of(&chip(None, "HEAD"), oid(1)).is_none());
        let remote = Label::of(&chip(Some(RefKind::Remote), "origin/main"), oid(1)).unwrap();
        assert_eq!(remote.end(), End::RemoteBranch("origin/main"));
    }

    #[test]
    fn a_drop_is_for_the_label_there_or_the_first_branch_of_the_commit() {
        let model = history(&[
            ("a", "", &[(RefKind::Tag, "v1"), (RefKind::Branch, "zebra"), (RefKind::Branch, "apple")]),
            ("b", "", &[(RefKind::Remote, "origin/main")]),
        ]);
        let tag = chip(Some(RefKind::Tag), "v1");
        let remote = chip(Some(RefKind::Remote), "origin/main");
        assert_eq!(target(&model, 0, None), End::Branch("apple"));
        assert_eq!(target(&model, 0, Some(&tag)), End::Branch("apple"));
        assert_eq!(target(&model, 1, Some(&remote)), End::RemoteBranch("origin/main"));
        assert_eq!(target(&model, 1, None), End::Commit);
    }
}
