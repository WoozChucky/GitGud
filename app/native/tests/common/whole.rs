//! The whole window with all views, a real core and real repositories.

use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::shell::{self, Shell};
use gpui_kit::{Entity, TestAppContext};
use gud_store::{Session, SessionTab};

use super::place::{until, wait, Place};
use super::Ui;

/// The whole window, with these repositories open and the last one in front.
pub fn start<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
    let model = place.model(cx);
    let core = model.read_with(cx, |model, _| model.bridge().core().clone());
    let tab = |path: &&str| SessionTab { path: (*path).into(), alias: None, parent: None };
    let session =
        Session { tabs: open.iter().map(tab).collect(), active: open.last().map(|path| (*path).to_owned()) };
    core.set_session(session, core.list_profiles().unwrap().active).unwrap();
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| Shell::new(&of, window, cx));
    ui.cx.update(shell::init); // after the keys of the fields, as in the program
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    if !open.is_empty() {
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
                repo.error().is_some() || (data.stashes.is_some() && data.remotes.is_some())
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
