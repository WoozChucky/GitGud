//! What screen readers are told about the list, and what they can do with it.
//! The rows are no elements, so all of it is said here: each is an option of
//! the list, with a name, a place, and what a press does.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::accesskit::{Node, NodeId, Rect};
use gpui::{
    A11ySubtreeBuilder, AccessibleAction as Action, App, Bounds, Context, Entity, Pixels, Role, Window,
};
use gud_graph::geometry::ROW_HEIGHT;
use gud_graph::Oid;

use super::{GraphView, Row};
use crate::dates;
use crate::texts::texts;

/// The rows that were told, by the number they have there. None stands for the
/// changes; a commit is told by its id, because its row may be another one by
/// the time somebody presses it.
pub type Told = Rc<RefCell<Vec<(NodeId, Option<Oid>)>>>;

const ACTIONS: [Action; 2] = [Action::Click, Action::ScrollIntoView];

impl GraphView {
    /// All that a row says, whether it is visible or not.
    fn name(&self, row: Row, cx: &App) -> String {
        let model = &self.shown.model;
        let commit = match row {
            Row::Changes => None,
            Row::Commit(row) => model.commit(row).map(|commit| (row, commit)),
        };
        let Some((row, commit)) = commit else {
            return match self.shown.conflicts {
                0 => texts(cx).with("tabs.commits.wip", &[("n", &self.shown.changes)]),
                conflicts => texts(cx).with("conflicts.waiting", &[("n", &conflicts)]),
            };
        };
        let refs = model.refs(row);
        let current = refs.and_then(|refs| refs.current());
        let is_detached = model.head_row == Some(row) && model.head_branch.is_none();
        let mut parts = vec![commit.subject.to_owned()];
        parts.extend(is_detached.then(|| "HEAD".to_owned()));
        parts.extend(refs.into_iter().flat_map(|refs| refs.shown()).map(|label| {
            if current == Some(label) {
                format!("HEAD: {}", label.name)
            } else {
                label.name.to_string()
            }
        }));
        parts.extend([commit.author.name.to_string(), dates::when(commit.time, cx).to_string()]);
        parts.retain(|part| !part.is_empty());
        parts.join(", ")
    }

    /// The visible rows, and the selected one wherever it is. `scale` is that of
    /// the screen, whose pixels count here.
    pub fn told(&self, scale: f32, cx: &App) -> Vec<(Option<Oid>, Node)> {
        let (frame, shown) = (&self.frame, &self.shown);
        let visible = |row: Row| {
            let bounds = frame.row_bounds(row).intersect(&frame.bounds);
            (bounds.size.height > gpui::px(0.)).then_some(bounds)
        };
        let mut rows: Vec<Row> = frame.rows.iter().map(|(row, _)| *row).collect();
        rows.extend(frame.selected.filter(|row| !rows.contains(row)));
        let total = (shown.model.len() + shown.offset()) as usize;
        let node = |row: Row| {
            let mut node = Node::new(Role::ListBoxOption);
            node.set_label(self.name(row, cx));
            node.set_selected(frame.selected == Some(row));
            node.set_position_in_set(shown.index(row) as usize + 1);
            node.set_size_of_set(total);
            if let Some(bounds) = visible(row) {
                node.set_bounds(on_screen(bounds, scale));
            }
            ACTIONS.into_iter().for_each(|action| node.add_action(action));
            node
        };
        rows.into_iter().map(|row| (shown.oid(row), node(row))).collect()
    }

    /// What a screen reader does with a row that it was told about.
    pub fn act(&mut self, told: Option<Oid>, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let row = match told {
            None => (self.shown.changes > 0).then_some(Row::Changes),
            Some(oid) => self.shown.model.row_of(&oid).map(Row::Commit),
        };
        let Some(row) = row else { return };
        if action == Action::Click {
            self.focus.focus(window, cx);
            self.pick(row, cx);
        } else {
            let top = f64::from(self.shown.index(row)) * ROW_HEIGHT;
            self.scroll.show(top, ROW_HEIGHT, self.frame.extent);
        }
        cx.notify();
    }
}

fn on_screen(bounds: Bounds<Pixels>, scale: f32) -> Rect {
    let pixels = |at: Pixels| f64::from(f32::from(at) * scale);
    Rect {
        x0: pixels(bounds.left()),
        y0: pixels(bounds.top()),
        x1: pixels(bounds.right()),
        y1: pixels(bounds.bottom()),
    }
}

/// Puts the rows into the tree of the window. `told` then has their numbers.
pub fn tell(rows: Vec<(Option<Oid>, Node)>, told: Told) -> impl FnOnce(&mut A11ySubtreeBuilder) + 'static {
    move |builder| {
        for (oid, node) in rows {
            let id = builder.synthetic_node_id(oid.map(|oid| oid.to_string()));
            let is_selected = node.is_selected() == Some(true);
            if !builder.push_child(id, node) {
                continue;
            }
            told.borrow_mut().push((id, oid));
            if is_selected {
                builder.parent_node().set_active_descendant(id);
            }
        }
    }
}

/// While the window is painted, which is after all of it was told.
pub fn listen(told: &Told, view: &Entity<GraphView>, window: &mut Window) {
    for (id, oid) in told.take() {
        for action in ACTIONS {
            let view = view.clone();
            window.on_a11y_action(id, action, move |_, window, cx| {
                view.update(cx, |view, cx| view.act(oid, action, window, cx));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::accesskit::Node;
    use gpui::{div, prelude::*, Context, Window};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, VisualTestContext};

    use super::super::made_up::oid;
    use super::*;

    /// What the list says of itself.
    type Active = Rc<RefCell<Option<NodeId>>>;

    /// A list with the changes and two commits, one of which is selected.
    struct List {
        selected: Option<Option<Oid>>,
        told: Told,
        active: Active,
    }

    impl Render for List {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = [None, Some(oid(1)), Some(oid(2))].map(|row| {
                let mut node = Node::new(Role::ListBoxOption);
                node.set_selected(self.selected == Some(row));
                (row, node)
            });
            self.told.take();
            let (tell, active) = (tell(rows.into(), self.told.clone()), self.active.clone());
            div().id("list").role(Role::ListBox).a11y_synthetic_children(move |builder| {
                tell(builder);
                active.replace(builder.parent_node().active_descendant());
            })
        }
    }

    /// The focus is in the list, so this is what a screen reader reads aloud
    /// when the arrows move the selection.
    #[gpui_kit::test]
    fn the_list_says_which_row_is_selected(cx: &mut TestAppContext) {
        let (told, active) = (Told::default(), Active::default());
        let (of, says) = (told.clone(), active.clone());
        let window = cx.add_window(|_, _| List { selected: None, told: of, active: says });
        VisualTestContext::from_window(window.into(), cx).simulate_accessibility_activation();
        for selected in [Some(None), Some(Some(oid(1))), Some(Some(oid(2))), None] {
            window.update(cx, |list, _, cx| (list.selected, _) = (selected, cx.notify())).unwrap();
            cx.update_window(window.into(), |_, window, cx| window.render_frame(cx)).unwrap();
            let told = told.borrow();
            assert_eq!(told.len(), 3);
            let id = selected.and_then(|row| told.iter().find(|(_, other)| *other == row));
            assert_eq!(*active.borrow(), id.map(|(id, _)| *id), "{selected:?}");
        }
    }
}
