//! The settings, the profiles, the accounts and signing in, in the whole window
//! with a real core.

mod common;

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt as _;

use common::place::{until, wait, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, Page};
use gpui_kit::{Entity, Role, TestAppContext};
use gud_app::Core;
use gud_store::{ProfileDraft, UiSettings};
use gud_ui_core::history::SettingsTab;

fn core(model: &Entity<AppModel>, ui: &mut Ui) -> Core {
    model.read_with(ui.cx, |model, _| model.bridge().core().clone())
}

fn show(ui: &mut Ui, tab: SettingsTab) {
    ui.with(|_, cx| gitgud_native::settings::open(tab, cx));
}

/// The settings alone, at this tab, in a window that shows all of it.
fn at<'a>(place: &Place, tab: SettingsTab, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>, Core) {
    let (mut ui, model) = start(place, &[], cx);
    ui.resize(1000., 1600.);
    show(&mut ui, tab);
    let core = core(&model, &mut ui);
    (ui, model, core)
}

/// What is stored.
fn stored(core: &Core) -> UiSettings {
    core.get_settings().unwrap().ui
}

fn becomes(ui: &mut Ui, what: &str, is_so: impl Fn() -> bool) {
    until(ui.cx, what, |_| is_so());
    ui.with(|_, _| ());
}

/// What went wrong, the latest first.
fn errors(ui: &mut Ui) -> Vec<String> {
    ui.with(|_, cx| {
        let texts = gitgud_native::texts::texts(cx);
        app::notices(cx).read(cx).items().iter().map(|notice| notice.facts.label().text(&texts)).collect()
    })
}

/// As long as it is there, nobody can write the file.
fn locked(place: &Place, file: &str) -> File {
    OpenOptions::new().read(true).share_mode(0).open(place.path(file)).unwrap()
}

/// Writes something else into a field.
fn fill(ui: &mut Ui, label: &str, text: &str) {
    ui.click(label);
    ui.press("ctrl-a");
    match text {
        "" => ui.press("delete"),
        text => ui.write(text),
    }
}

fn value(ui: &mut Ui, label: &str) -> String {
    ui.find(label).value().unwrap_or_default().to_owned()
}

/// Everything a screen reader finds, also what is only text.
fn text(ui: &mut Ui) -> String {
    ui.with(|window, _| window.debug_a11y_tree_json()).unwrap()
}

fn names(model: &Entity<AppModel>, ui: &mut Ui) -> Vec<String> {
    model.read_with(ui.cx, |model, _| model.profiles().iter().map(|one| one.name.clone()).collect())
}

/// Another profile, which is shown.
fn new_profile(ui: &mut Ui, model: &Entity<AppModel>, name: &str) {
    let draft = ProfileDraft { name: name.into(), color: "#61afef".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(draft, cx).detach());
    is_shown(ui, model, name);
}

fn is_shown(ui: &mut Ui, model: &Entity<AppModel>, name: &str) {
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| {
            !model.is_switching() && model.profile().is_some_and(|one| one.name == name)
        })
    });
    ui.with(|_, _| ());
}

// ---- the page and the profiles ----

#[gpui_kit::test]
fn the_page_leads_to_all_of_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, _) = at(&place, SettingsTab::Profile, cx);
    assert_eq!(ui.focused(), ["Exit settings"]);
    let page = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.page());
    for (name, tab) in [
        ("General", SettingsTab::General),
        ("Edit", SettingsTab::Edit),
        ("External tools", SettingsTab::Tools),
        ("AI", SettingsTab::Ai),
        ("Integrations", SettingsTab::Integrations),
        ("Profile", SettingsTab::Profile),
    ] {
        ui.press("tab");
        ui.tab_to(name);
        ui.press("enter");
        assert_eq!(page(&mut ui), Page::Settings(tab));
        assert_eq!(ui.find(name).selected(), Some(true));
        assert_eq!(ui.focused(), [name], "the keyboard stays where it was");
    }
    ui.click("About and feedback");
    assert!(ui.is_open());
    ui.press("escape");
    ui.click("Exit settings");
    assert_eq!(page(&mut ui), Page::Repositories);
}

#[gpui_kit::test]
fn a_change_that_cannot_be_saved_goes_back_and_says_so(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::Profile, cx);
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(|ui| ui.sync.minutes = 5, cx)));
    becomes(&mut ui, "it is saved", || stored(&core).sync.minutes == 5);
    fill(&mut ui, "Commit name", "Ada");
    ui.press("enter");
    let saved = || core.list_profiles().unwrap().profiles[0].git_name.clone();
    becomes(&mut ui, "it is saved", || saved() == "Ada");

    let lock = [locked(&place, "config/profiles.toml"), locked(&place, "config/settings.toml")];
    fill(&mut ui, "Commit name", "Bob");
    ui.press("enter");
    ui.click("Colour 3");
    let minutes = |minutes: u32| move |ui: &mut UiSettings| ui.sync.minutes = minutes;
    // Two in a row, of which neither is saved: what comes back is what was.
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(minutes(10), cx)));
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(minutes(30), cx)));
    ui.with(|_, cx| assert_eq!(app::settings(cx).sync.minutes, 30, "it counts at once"));
    shows(&mut ui, "both files are named", |ui| errors(ui).len() == 2);
    shows(&mut ui, "what was is back", |ui| value(ui, "Commit name") == "Ada");
    until(ui.cx, "both are tried", |cx| cx.update(|cx| app::settings(cx).sync.minutes == 5));
    drop(lock);
    ui.with(|_, cx| assert_eq!(app::settings(cx).sync.minutes, 5));
    assert_eq!((value(&mut ui, "Commit name").as_str(), saved().as_str()), ("Ada", "Ada"));
    assert_eq!(ui.find("Colour 1").checked(), Some(true));
    assert_eq!(stored(&core).sync.minutes, 5);
}

#[gpui_kit::test]
fn two_quick_changes_are_both_kept(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::Profile, cx);
    // Leaving the field with a press on something that is saved too.
    fill(&mut ui, "Name", "  Home ");
    ui.click("Colour 2");
    fill(&mut ui, "Commit email", "me@example.com");
    ui.click("Colour 4");
    until(ui.cx, "all is saved", |_| {
        let saved = core.list_profiles().unwrap().profiles.remove(0);
        (saved.name.as_str(), saved.color.as_str(), saved.git_email.as_str())
            == ("Home", "#e5c07b", "me@example.com")
    });
    wait(ui.cx, 50);
    assert_eq!(names(&model, &mut ui), ["Home"]);
    assert_eq!((value(&mut ui, "Name").as_str(), errors(&mut ui).len()), ("Home", 0));
    assert_eq!(ui.find("Colour 4").checked(), Some(true));

    // A profile has a name.
    fill(&mut ui, "Name", "");
    ui.press("enter");
    assert_eq!(value(&mut ui, "Name"), "Home");
}

#[gpui_kit::test]
fn another_profile_shows_its_own_settings(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::Profile, cx);
    new_profile(&mut ui, &model, "Work");
    assert_eq!(value(&mut ui, "Name"), "Work");
    fill(&mut ui, "Commit name", "Half ty");
    // Not with the mouse, which would leave the field and save it.
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    assert_eq!((value(&mut ui, "Name").as_str(), value(&mut ui, "Commit name").as_str()), ("Default", ""));
    wait(ui.cx, 50);
    let saved = core.list_profiles().unwrap().profiles;
    assert!(saved.iter().all(|one| one.git_name.is_empty()), "{saved:?}");

    // One that was asked for before the switch belongs to the profile of then.
    ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.switch_profile("work", cx);
            model.change_settings(|ui| ui.sync.minutes = 60, cx);
        });
    });
    is_shown(&mut ui, &model, "Work");
    assert_eq!((stored(&core).sync.minutes, ui.with(|_, cx| app::settings(cx).sync.minutes)), (1, 1));
    core.switch_profile("default".into()).unwrap();
    assert_eq!(stored(&core).sync.minutes, 60);
}

#[gpui_kit::test]
fn the_default_and_the_active_profile_cannot_be_deleted(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, _) = at(&place, SettingsTab::Profile, cx);
    assert!(!ui.has("Delete"), "the default one is the active one");
    new_profile(&mut ui, &model, "Work");
    assert!(!ui.has("Delete"), "one is the default, the other the active one");
    ui.click("Switch");
    is_shown(&mut ui, &model, "Default");
    ui.click("Delete");
    assert!(ui.has("Delete profile Work?"));
    ui.press("escape");
    assert_eq!(names(&model, &mut ui), ["Default", "Work"], "only after a yes");
    ui.click("Delete");
    ui.press("tab");
    ui.tab_to("Delete");
    ui.press("enter");
    until(ui.cx, "it is gone", |cx| model.read_with(cx, |model, _| model.profiles().len() == 1));

    // Whoever asks all the same is told.
    ui.with(|_, cx| model.update(cx, |model, cx| model.delete_profile("default", cx)));
    shows(&mut ui, "the refusal", |ui| errors(ui).len() == 1);
    assert_eq!(names(&model, &mut ui), ["Default"]);
}

#[gpui_kit::test]
fn a_deleted_profile_leaves_no_news_and_logins(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::Profile, cx);
    new_profile(&mut ui, &model, "Work");
    let vault = core.vault().unwrap();
    vault.set_token("github", "the-token").unwrap();
    ui.with(|_, cx| app::tell_error("Of the last one", cx));
    ui.click("Switch");
    is_shown(&mut ui, &model, "Default");
    assert!(errors(&mut ui).is_empty());
    ui.with(|_, cx| model.update(cx, |model, cx| model.delete_profile("work", cx)));
    until(ui.cx, "it is gone", |cx| model.read_with(cx, |model, _| model.profiles().len() == 1));
    assert_eq!(vault.token("github"), None);

    // The next one gets the same id.
    new_profile(&mut ui, &model, "Work");
    assert_eq!(model.read_with(ui.cx, |model, _| model.profile().unwrap().id.clone()), "work");
    assert!(errors(&mut ui).is_empty(), "{:?}", errors(&mut ui));
    assert!(!core.github_token_status());
}

#[gpui_kit::test]
fn settings_that_cannot_be_read_can_not_be_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    std::fs::create_dir_all(place.path("config")).unwrap();
    std::fs::write(place.path("config/settings.toml"), "[ui]\nlocale = \"en\"\n[ui.sync]\nminutes = 7\n")
        .unwrap();
    let lock = locked(&place, "config/settings.toml");
    let model = place.model(cx);
    let of = model.clone();
    let (mut ui, _) = Ui::open(cx, |window, cx| gitgud_native::shell::Shell::new(&of, window, cx));
    ui.with(|_, cx| model.update(cx, |model, cx| model.start(cx)));
    show(&mut ui, SettingsTab::Profile);
    assert!(ui.has("Exit settings") && !ui.has("Commit name"), "nothing that is not the user's is shown");
    // Something else can still ask for it, such as a switch in the history.
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(|ui| ui.sync.minutes = 9, cx)));
    ui.with(|_, cx| assert_ne!(app::settings(cx).sync.minutes, 9));
    assert_eq!(errors(&mut ui).len(), 1);
    drop(lock);
    ui.wait(6000);
    shows(&mut ui, "they can be changed now", |ui| ui.has("Commit name"));
    let core = core(&model, &mut ui);
    assert_eq!(stored(&core).sync.minutes, 7);
}
