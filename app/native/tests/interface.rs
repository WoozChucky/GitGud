//! The choice of the other interface, and what the last run left to say. The
//! change itself is in `tools/test-switch.ps1`, with the real programs.

mod common;

use common::place::{until, Place};
use common::whole::{shows, start};
use common::Ui;
use futures::FutureExt as _;
use gitgud_native::app::notices;
use gitgud_native::settings::interface_row;
use gitgud_native::switch;
use gpui_kit::{div, prelude::*, Context, FocusHandle, Focusable, TestAppContext, Window};
use gud_ui_core::notices::Facts;
use serde_json::json;

const ASK: &str = "Restart GitGud to change the interface?";

/// Stands in for the page of the settings.
struct Page(FocusHandle);

impl Focusable for Page {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.0).child(interface_row(window, cx))
    }
}

fn chosen(ui: &mut Ui) -> Option<String> {
    ui.find("Interface").value().map(Into::into)
}

fn choose_web(ui: &mut Ui) {
    ui.click("Interface");
    ui.click("Standard");
    assert!(ui.has(ASK));
}

#[gpui_kit::test]
fn the_row_asks_first_and_shows_what_really_runs(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let model = place.model(cx);
    let (mut ui, _) = Ui::open(cx, |_, cx| Page(cx.focus_handle()));
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    assert_eq!(chosen(&mut ui).as_deref(), Some("Native (preview)"));

    choose_web(&mut ui);
    ui.click("Cancel");
    assert!(!ui.is_open());
    assert_eq!(chosen(&mut ui).as_deref(), Some("Native (preview)"));

    // Here is no program that could change.
    choose_web(&mut ui);
    ui.click("Restart");
    until(ui.cx, "it says nothing", |cx| {
        cx.update(|cx| {
            notices(cx).read(cx).items().iter().any(
                |notice| matches!(&notice.facts, Facts::Error { text } if text == "there is no window yet"),
            )
        })
    });
    assert_eq!(chosen(&mut ui).as_deref(), Some("Native (preview)"));
}

#[gpui_kit::test]
fn what_the_last_run_could_not_save_is_told_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let folder = gud_store::Settings::dir();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("ui-state.json"),
        json!({ "version": 1, "imported": true, "values": { "gg.unsaved": true } }).to_string(),
    )
    .unwrap();
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    shows(&mut ui, "it is not told", |ui| ui.has("Notifications, 1 unread"));
    let state = model.read_with(ui.cx, |model, _| model.bridge().core().ui_state_all().unwrap());
    assert!(!state.values.contains_key("gg.unsaved"));
}

/// Tabs are saved a moment after they changed, which is too late for a program
/// that ends for the other one.
#[gpui_kit::test]
fn a_change_takes_the_tabs_of_the_last_moment_along(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (first, second) = (place.repo("a"), place.repo("b"));
    let (ui, model) = start(&place, &[&first, &second], cx);
    let core = model.read_with(ui.cx, |model, _| model.bridge().core().clone());
    let tabs = || core.get_settings().unwrap().session.unwrap_or_default().tabs.len();
    ui.cx.update(|cx| model.update(cx, |model, cx| model.close(&second, cx)));
    assert_eq!(tabs(), 2, "it was saved at once");
    // At once: a moment later they would be saved in any case.
    let _ = switch::save_rest(&model, &mut ui.cx.to_async()).now_or_never();
    futures::executor::block_on(core.run_ordered(|_| Ok(()))).unwrap();
    assert_eq!(tabs(), 1);
}

/// Web notes that native can be tried. Here it leads to the way back.
#[gpui_kit::test]
fn the_bell_shows_the_note_of_the_web_interface(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("a");
    let (mut ui, model) = start(&place, &[&path], cx);
    ui.with(|_, cx| notices(cx).update(cx, |all, cx| all.add(Facts::Native, false, cx)));
    ui.click("Notifications, 1 unread");
    ui.click("Try the native interface?");
    until(ui.cx, "the settings open", |cx| {
        model.read_with(cx, |model, _| matches!(model.page(), gitgud_native::app::Page::Settings(_)))
    });
    ui.wait(100);
    assert_eq!(chosen(&mut ui).as_deref(), Some("Native (preview)"), "the way back is not there");
}
