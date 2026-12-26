//! The whole window with all views, a real core and real repositories.

use std::time::{Duration, Instant};

use gitgud_native::app::AppModel;
use gitgud_native::shell::{self, Shell};
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{point, px, ElementId, Entity, MouseButton, TestAppContext};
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

/// Picks this from the menu of this line.
pub fn choose(ui: &mut Ui, line: &str, entry: &str) {
    shows(ui, line, |ui| ui.has(line));
    let at = ui.find(line).bounds().center();
    ui.with(|window, cx| window.pointer_down(at, MouseButton::Right, cx));
    ui.with(|window, cx| window.pointer_up(at, MouseButton::Right, cx));
    let entry = ui.with(|window, _| {
        let found = window.find_all_by_label(entry);
        let found = found.into_iter().find(|one| one.path().contains(&ElementId::from("menu")));
        found.map(|one| one.bounds()).unwrap_or_else(|| panic!("no {entry} in the menu"))
    });
    ui.click_at(entry.center());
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

/// Comments of one line and of more, with words that do not fill their lines.
pub fn uneven_comments() -> [(u64, String); 3] {
    let long = "Internationalisation unquestionably misunderstandings ".repeat(3);
    [(1, "Short".into()), (2, long), (3, "One line\n\nand another one\n\nThe end".into())]
}

/// The list is as high as the comments in it with what is between them: the
/// field begins right below the last one. Also with a scrollbar, and where a
/// pixel is no whole number of others.
pub fn comments_fill_their_list(height: f32, ui: &mut Ui) {
    for scale in [1., 1.25, 1.5, 2.] {
        ui.scale(scale);
        ui.resize(1200., height);
        wait(ui.cx, 50);
        // The end of the sidebar, for those that are there.
        ui.wheel(point(px(130.), px(300.)), -5000.);
        wait(ui.cx, 50);
        let all = ui.elements();
        let named = |is_it: fn(&str) -> bool| {
            let found = all.iter().filter(move |element| element.label().is_some_and(is_it));
            found.map(|element| element.bounds())
        };
        // Which comes last depends on the server.
        let last = named(|name| name == "Short" || name.ends_with("The end"));
        let last = last.max_by_key(|last| last.bottom()).unwrap();
        let field = named(|name| name == "Write a comment…").next().unwrap();
        // What is around a comment, the gap, and the line around the field.
        let gap = field.top() - last.bottom();
        assert!(gap >= px(15.) && gap <= px(17.), "{scale}: {gap:?}");
    }
}
