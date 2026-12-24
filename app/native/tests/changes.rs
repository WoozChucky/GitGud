//! The changed files, the commit box, a commit and conflicts, as a user meets
//! them, with a real core and real repositories.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::place::{git, until, write, Place};
use common::Ui;
use gitgud_native::app::{flow, AppModel, RepoState};
use gitgud_native::shell::{self, Shell};
use gpui_kit::{Entity, TestAppContext};
use gud_store::{Session, SessionTab};
use gud_ui_core::repo::Operation;

/// The whole window, with these repositories open and the last one in front.
fn start<'a>(place: &Place, open: &[&str], cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>) {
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
    is_read(&mut ui, &model);
    (ui, model)
}

/// Waits until all of what is in front is there.
fn is_read(ui: &mut Ui, model: &Entity<AppModel>) {
    until(ui.cx, "it is read", |cx| {
        model.read_with(cx, |model, cx| {
            let repo = model.active().map(|repo| repo.read(cx));
            repo.is_some_and(|repo| {
                let data = repo.data();
                data.stashes.is_some() && data.remotes.is_some() && data.graph.is_some()
            })
        })
    });
    ui.with(|_, _| ());
}

fn front(ui: &mut Ui, model: &Entity<AppModel>) -> Entity<RepoState> {
    model.read_with(ui.cx, |model, _| model.active().cloned().unwrap())
}

/// Nobody has to wait for Git to stage the next file, and Git cannot do two of
/// these at a time.
#[gpui_kit::test]
fn commands_that_change_the_index_take_turns(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let names: Vec<String> = (0..12).map(|at| format!("file-{at:02}")).collect();
    for name in &names {
        write(&path, name, "text\n");
    }
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = front(&mut ui, &model);
    let ended = Rc::new(RefCell::new(Vec::new()));
    ui.with(|window, cx| {
        for name in names.clone() {
            let ended = ended.clone();
            flow::start(&repo, window, cx, async move |flow| {
                let file = name.clone();
                let work =
                    |core: gud_app::Core, path| async move { core.stage_files(path, vec![file]).await };
                let run = flow.run(Operation::Stage, work).await;
                ended.borrow_mut().push((name, flow.say(run, None)));
            });
        }
    });
    until(ui.cx, "all are done", |_| ended.borrow().len() == names.len());
    let all: Vec<_> = names.iter().map(|name| (name.clone(), true)).collect();
    assert_eq!(*ended.borrow(), all);
    assert_eq!(git(&path, &["diff", "--cached", "--name-only"]).lines().count(), names.len());
}
