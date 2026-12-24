//! Finds a repository or clones one, from anywhere.

use gpui::{div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable as _, Subscription, Window};

use super::clone::ClonePanel;
use super::home::{open_folder, Finder};
use crate::app::{AppModel, Shown};
use crate::overlay::{self, Modal, ModalId};
use crate::texts::Translate as _;
use crate::ui::{IconButton, IconName, Segment};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Find,
    Clone,
}

pub struct RepoDialog {
    tab: Tab,
    finder: Option<Entity<Finder>>,
    clone: Option<Entity<ClonePanel>>,
    id: ModalId,
    _done: [Subscription; 2],
}

pub fn open(tab: Tab, window: &mut Window, cx: &mut App) {
    // Shown once the click is over that opens it.
    window.defer(cx, move |window, cx| {
        let view = cx.new(|cx| {
            let model = AppModel::get(cx);
            let profile = model.read(cx).ticket();
            // Whoever asked for the repository, and from wherever: the dialog
            // has done its work. Another profile has other repositories.
            let done = [
                cx.subscribe_in(&model, window, |this: &mut RepoDialog, _, _: &Shown, window, cx| {
                    this.close(window, cx);
                }),
                cx.observe_in(&model, window, move |this, _, window, cx| {
                    if !profile.holds() {
                        this.close(window, cx);
                    }
                }),
            ];
            let mut dialog = RepoDialog { tab, finder: None, clone: None, id: ModalId::NONE, _done: done };
            dialog.show(tab, window, cx);
            dialog
        });
        let (first, of) = (view.read(cx).first(cx), view.downgrade());
        let modal = Modal::new(cx.t("repoDialog.open"), view.clone(), first).width(px(820.)).height(px(600.));
        // A press beside it must not lose what is typed for a clone.
        let modal = modal.close_on_backdrop_if(move |cx| {
            of.upgrade().is_some_and(|dialog| dialog.read(cx).tab == Tab::Find)
        });
        let id = overlay::open_modal(modal, window, cx);
        view.update(cx, |view, _| view.id = id);
    });
}

impl RepoDialog {
    /// Not from inside of its own update.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        window.defer(cx, move |window, cx| overlay::close_modal(id, window, cx));
    }

    fn show(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        match tab {
            Tab::Find => {
                self.clone = None;
                self.finder = Some(cx.new(|cx| Finder::new(window, cx)));
            }
            Tab::Clone => {
                self.finder = None;
                self.clone = Some(cx.new(|cx| ClonePanel::new(window, cx)));
            }
        }
        cx.notify();
    }

    fn first(&self, cx: &App) -> FocusHandle {
        let finder = self.finder.as_ref().map(|finder| finder.focus_handle(cx));
        let clone = self.clone.as_ref().map(|clone| clone.focus_handle(cx));
        finder.or(clone).unwrap_or_else(|| cx.focus_handle())
    }
}

impl Render for RepoDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let tabs = Segment::new("tabs", [cx.t("repoDialog.find"), cx.t("repoDialog.clone")])
            .chosen(usize::from(self.tab == Tab::Clone))
            .on_choose(move |chosen, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let tab = if chosen == 0 { Tab::Find } else { Tab::Clone };
                    if tab != this.tab {
                        this.show(tab, window, cx);
                        this.first(cx).focus(window, cx);
                    }
                });
            });
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(tabs)
            .child(open_folder(cx))
            .child(div().flex_1())
            .child(
                IconButton::new("close", IconName::Cross, cx.t("common.close"))
                    .on_click(super::parts::close_top),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(head)
            .children(self.finder.clone().map(|finder| div().flex_1().min_h_0().child(finder)))
            .children(self.clone.clone().map(|clone| div().flex_1().min_h_0().child(clone)))
    }
}
