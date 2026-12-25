//! The whole window with all views, a real core and real repositories.

use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::shell::{self, Shell};
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{Entity, TestAppContext};
use gud_store::{Session, SessionTab};

use super::place::{until, wait, Place};
use super::Ui;

/// The whole window, with these repositories open and the last one in front.
pub fn start<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let tab = |path: &&str| SessionTab { path: (*path).into(), alias: None, parent: None };
    start_with(place, open.iter().map(tab).collect(), cx)
}

/// The same, where some can be submodules of others.
pub fn start_with<'a>(
    place: &Place,
    tabs: Vec<SessionTab>,
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<AppModel>) {
    let model = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let session = Session { active: tabs.last().map(|tab| tab.path.clone()), tabs };
    let is_empty = session.tabs.is_empty();
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    ui.cx.update(shell::init); // after the keys of the fields, as in the program
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    if !is_empty {
        is_read(&mut ui, &model);
    }
    (ui, model)
}

/// Waits until all of what is in front is there.
pub fn is_read(ui: &mut Ui, model: &Entity<AppModel>) {
    until(ui.cx, "it is read", |cx| {
        model.read_with(cx, |model, cx| {
            let repo = model.active().map(|repo| repo.read(cx));
            repo.is_some_and(|repo| {
                let data = repo.data();
                // Each list that comes later moves what is below it.
                let is_all = [
                    data.branches.is_some(),
                    data.remotes.is_some(),
                    data.remote_branches.is_some(),
                    data.stashes.is_some(),
                    data.tags.is_some(),
                    data.worktrees.is_some(),
                    data.submodules.is_some(),
                ];
                repo.error().is_some() || !is_all.contains(&false)
            })
        })
    });
    ui.with(|_, _| ());
}

/// `until` for what the window shows.
pub fn shows(ui: &mut Ui, what: &str, is_there: impl Fn(&mut Ui) -> bool) {
    let start = Instant::now();
    while !is_there(ui) {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        wait(ui.cx, 5);
    }
}

fn head(ui: &mut Ui, section: &str) -> Option<ElementSnapshot> {
    let id = format!("head:{section}");
    ui.with(|window, _| window.try_find(id))
}

/// Opens or closes a section of the sidebar, by the name it is remembered with,
/// such as "pulls". Those of servers come late and move the others.
pub fn fold(ui: &mut Ui, section: &str, is_open: bool) {
    shows(ui, section, |ui| {
        let Some(head) = head(ui, section) else { return false };
        if head.expanded() != Some(is_open) {
            ui.click_at(head.bounds().center());
        }
        head.expanded() == Some(is_open)
    });
}

/// The number in the heading of a section.
pub fn count(ui: &mut Ui, section: &str) -> Option<String> {
    head(ui, section)?.description().map(Into::into)
}
