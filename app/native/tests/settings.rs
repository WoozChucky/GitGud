//! The settings, the profiles, the accounts and signing in, in the whole window
//! with a real core.

mod common;

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt as _;
use std::sync::atomic::{AtomicBool, Ordering};

use common::host::Host;
use common::place::{git, runtime, until, wait, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, Page};
use gitgud_native::overlay::ConfirmDialog;
use gpui_kit::test::{ElementSnapshot, TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Entity, MouseButton, Role, SharedString, TestAppContext};
use gud_app::addresses::set_addresses;
use gud_app::updating::UpdateInfo;
use gud_app::{Core, CoreTask, Event, ProfileId};
use gud_store::ai::ProviderConfig;
use gud_store::credentials::set_stuck;
use gud_store::{ProfileDraft, Settings, UiSettings, Vault};
use gud_ui_core::history::SettingsTab;
use gud_update::testing::Feed;
use serde_json::json;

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

fn active(core: &Core) -> ProfileId {
    core.list_profiles().unwrap().active.into()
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

/// Answers the question that is open with yes.
fn agree(ui: &mut Ui, button: &str) {
    ui.press("tab");
    ui.tab_to(button);
    ui.press("enter");
}

/// While it is there, no secret of the first profile can be stored or deleted.
/// The other tests share the store, so it also ends when a test fails.
struct Stuck;

impl Stuck {
    fn now() -> Self {
        set_stuck("default", true);
        Self
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        set_stuck("default", false);
    }
}

/// While it is there, nothing else that has its turn in the core is done.
struct Turn(Option<std::sync::mpsc::Sender<()>>, Option<CoreTask<()>>);

impl Turn {
    fn take(core: &Core) -> Self {
        let (done, waits) = std::sync::mpsc::channel::<()>();
        let turn = core.run_ordered(move |_| {
            let _ = waits.recv();
            Ok(())
        });
        Self(Some(done), Some(turn))
    }

    /// What was behind it is answered, up to the next one that waits.
    fn end(mut self, ui: &mut Ui) {
        self.0 = None;
        self.1 = None;
        wait(ui.cx, 100);
    }
}

/// Switches after what `begin` asks the core for, and the window hears of both
/// at once.
fn switches_at_once(
    ui: &mut Ui,
    model: &Entity<AppModel>,
    core: &Core,
    to: (&str, &str),
    begin: impl FnOnce(&mut Ui),
) {
    let turn = Turn::take(core);
    begin(ui);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile(to.0, cx)));
    let behind = core.run_ordered(|_| Ok(()));
    drop(turn);
    runtime().block_on(behind).unwrap();
    is_shown(ui, model, to.1);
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
    until(ui.cx, "both are tried", |cx| cx.update(|cx| app::settings(cx).sync.minutes == 5));
    shows(&mut ui, "what was is back", |ui| ui.find("Colour 1").checked() == Some(true));
    // Only not what was typed: that says what is wrong with it, and can be undone.
    let reason = |ui: &mut Ui| {
        let is_there =
            |one: &ElementSnapshot| one.label().is_some_and(|label| label.contains("profiles.toml"));
        ui.elements().iter().any(|one| one.role() == Some(Role::Alert) && is_there(one))
    };
    shows(&mut ui, "why it is not saved", reason);
    assert_eq!((value(&mut ui, "Commit name").as_str(), saved().as_str()), ("Bob", "Ada"));
    ui.click("Commit name");
    ui.press("ctrl-z"); // each letter was typed after a while
    ui.press("ctrl-z");
    assert_eq!(value(&mut ui, "Commit name"), "Ada");
    ui.press("ctrl-y");
    ui.press("ctrl-y");
    drop(lock);
    ui.with(|_, cx| assert_eq!(app::settings(cx).sync.minutes, 5));
    assert_eq!(stored(&core).sync.minutes, 5);
    ui.press("enter");
    becomes(&mut ui, "it is saved", || saved() == "Bob");
    shows(&mut ui, "nothing is wrong any more", |ui| !reason(ui));
}

#[gpui_kit::test]
fn a_name_that_is_refused_can_be_corrected(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, _) = at(&place, SettingsTab::Profile, cx);
    new_profile(&mut ui, &model, "Work");
    let long = "x".repeat(41);
    fill(&mut ui, "Name", &long);
    ui.press("enter");
    let alert = |ui: &mut Ui| ui.elements().iter().any(|one| one.role() == Some(Role::Alert));
    shows(&mut ui, "why not", alert);
    assert_eq!(
        (value(&mut ui, "Name"), names(&model, &mut ui)),
        (long, vec!["Default".into(), "Work".into()])
    );
    assert!(errors(&mut ui).is_empty(), "it is said beside the field");
    ui.press("backspace");
    ui.press("enter");
    until(ui.cx, "it is saved", |cx| model.read_with(cx, |model, _| model.profiles()[1].name.len() == 40));
    shows(&mut ui, "nothing is wrong any more", |ui| !alert(ui));

    // In another profile there is nothing left of it.
    fill(&mut ui, "Name", &"y".repeat(41));
    ui.press("enter");
    shows(&mut ui, "why not", alert);
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    assert_eq!((value(&mut ui, "Name").as_str(), alert(&mut ui)), ("Default", false));
}

/// Another window or a person can write the file at any time.
#[gpui_kit::test]
fn only_what_was_changed_is_written(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Edit, cx);
    ui.click("Amending the last commit");
    becomes(&mut ui, "it is saved", || !stored(&core).confirm.amend);
    let file = place.path("config/settings.toml");
    let by_hand =
        "# mine\n[ui.sync]\nminutes = 30\n[ui.confirm] # questions\namend = false\n[later]\nnew = 1\n";
    std::fs::write(&file, by_hand).unwrap();
    ui.click("Amending the last commit");
    becomes(&mut ui, "it is saved", || stored(&core).confirm.amend);
    let text = std::fs::read_to_string(&file).unwrap();
    for kept in ["# mine\n", "minutes = 30\n", "[ui.confirm] # questions\n", "[later]\nnew = 1\n"] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    until(ui.cx, "the other change shows too", |cx| cx.update(|cx| app::settings(cx).sync.minutes == 30));

    // What can no longer be read is told about, with where it is now.
    std::fs::write(&file, "this is [ no toml").unwrap();
    ui.click("Amending the last commit");
    shows(&mut ui, "where its copy is", |ui| {
        errors(ui).iter().any(|text| text.contains("could not read") && text.contains(".broken"))
    });
    assert_eq!(errors(&mut ui).len(), 1);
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
            model.change_settings(|ui| ui.sync.minutes = 60, cx);
            model.switch_profile("work", cx);
        });
    });
    is_shown(&mut ui, &model, "Work");
    assert_eq!((stored(&core).sync.minutes, ui.with(|_, cx| app::settings(cx).sync.minutes)), (1, 1));
    // One that fails here does not bring that one with it.
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(|ui| ui.confirm.amend = false, cx)));
    becomes(&mut ui, "it is saved", || !stored(&core).confirm.amend);
    let turn = Turn::take(&core);
    ui.with(|_, cx| {
        model.update(cx, |model, cx| {
            model.switch_profile("default", cx);
            // Nobody knows any more whose settings are shown.
            model.change_settings(|ui| ui.sync.minutes = 777, cx);
            assert_eq!(app::settings(cx).sync.minutes, 1);
        });
    });
    turn.end(&mut ui);
    is_shown(&mut ui, &model, "Default");
    assert!(text(&mut ui).contains("because another profile is active by now"));
    assert_eq!((stored(&core).sync.minutes, ui.with(|_, cx| app::settings(cx).sync.minutes)), (60, 60));
}

#[gpui_kit::test]
fn a_late_answer_brings_nothing_of_another_profile(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::General, cx);
    new_profile(&mut ui, &model, "Work");
    let change = |minutes| {
        let model = model.clone();
        move |ui: &mut Ui| {
            let change = move |ui: &mut UiSettings| ui.sync.minutes = minutes;
            ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(change, cx)));
        }
    };
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    switches_at_once(&mut ui, &model, &core, ("work", "Work"), change(10));
    // What comes back when a change fails is what this one had.
    let lock = locked(&place, "config/profiles/work.toml");
    change(5)(&mut ui);
    shows(&mut ui, "why not", |ui| errors(ui).iter().any(|error| error.contains("work.toml")));
    until(ui.cx, "it is back", |cx| cx.update(|cx| app::settings(cx).sync.minutes) != 5);
    assert_eq!(ui.with(|_, cx| app::settings(cx).sync.minutes), 1);
    drop(lock);
}

/// The answer to the first change does not hide the second one.
#[gpui_kit::test]
fn a_change_shows_while_the_one_before_is_saved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Profile, cx);
    let first = Turn::take(&core);
    fill(&mut ui, "Commit name", "Ada");
    ui.press("enter");
    let second = Turn::take(&core);
    ui.click("Colour 3");
    first.end(&mut ui);
    assert_eq!((value(&mut ui, "Commit name").as_str(), ui.find("Colour 3").checked()), ("Ada", Some(true)));
    second.end(&mut ui);
    let saved = core.list_profiles().unwrap().profiles.remove(0);
    assert_eq!((saved.git_name.as_str(), ui.find("Colour 3").checked()), ("Ada", Some(true)));
    assert_ne!(saved.color, ProfileDraft::default().color);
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
    let vault = Vault::new("work");
    vault.set_token("github", "the-token").unwrap();
    ui.with(|_, cx| app::tell_error("Of the last one", cx));
    let news = |cx: &gpui_kit::App| gitgud_native::memory::get("gg.notices.work", cx);
    let old = ui.with(|_, cx| news(cx)).unwrap();
    ui.click("Switch");
    is_shown(&mut ui, &model, "Default");
    assert!(errors(&mut ui).is_empty());
    ui.with(|_, cx| model.update(cx, |model, cx| model.delete_profile("work", cx)));
    until(ui.cx, "it is gone", |cx| model.read_with(cx, |model, _| model.profiles().len() == 1));
    assert_eq!(vault.token("github"), None);
    ui.with(|_, cx| assert_eq!(news(cx), None));

    // The next one gets another id, and nothing an older GitGud left there.
    let save = gud_ui_core::Save { key: "gg.notices.work-2".into(), value: old };
    ui.with(|_, cx| gitgud_native::memory::set(save, cx));
    new_profile(&mut ui, &model, "Work");
    assert_eq!(model.read_with(ui.cx, |model, _| model.profile().unwrap().id.clone()), "work-2");
    assert!(errors(&mut ui).is_empty(), "{:?}", errors(&mut ui));
    assert!(!core.github_token_status(active(&core)));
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

/// Whether it is in the card with this id or this name.
fn is_inside(ui: &mut Ui, card: &str) -> impl Fn(&ElementSnapshot) -> bool {
    let id = ElementId::from(SharedString::from(card.to_owned()));
    let is_it = |one: &ElementSnapshot| one.path().last() == Some(&id) || one.label() == Some(card);
    let groups = ui.elements().into_iter().filter(|one| one.role() == Some(Role::Group));
    let paths: Vec<_> = groups.filter(is_it).map(|one| one.path().to_vec()).collect();
    move |one| paths.iter().any(|path| one.path().starts_with(path))
}

/// Whether a card has this button.
fn inside(ui: &mut Ui, card: &str, button: &str) -> bool {
    let is_there = is_inside(ui, card);
    ui.elements().iter().any(|one| one.label() == Some(button) && is_there(one))
}

/// Of a dialog, whose button can have the name of one behind it.
fn click_last(ui: &mut Ui, button: &str) {
    let dialog = ElementId::from("dialog");
    click_the(ui, button, |one| one.path().contains(&dialog));
}

// ---- general, edit and external tools ----

/// The options of a choice, from the first to the last.
fn options(ui: &mut Ui, label: &str) -> Vec<String> {
    ui.click(label);
    let items = ui.elements().into_iter().filter(|one| one.role() == Some(Role::MenuItem));
    let items = items.filter_map(|one| one.label().map(str::to_owned)).collect();
    ui.press("escape");
    items
}

fn choose(ui: &mut Ui, label: &str, option: &str) {
    ui.click(label);
    click_the(ui, option, |one| one.role() == Some(Role::MenuItem));
}

/// One of several things with the same name.
fn click_the(ui: &mut Ui, label: &str, is_it: impl Fn(&ElementSnapshot) -> bool) {
    let found = ui.elements().into_iter().find(|one| one.label() == Some(label) && is_it(one));
    let found = found.unwrap_or_else(|| panic!("there is no such {label}"));
    ui.click_at(found.bounds().center());
}

/// A button of a card, not one of the same name elsewhere.
fn click_card(ui: &mut Ui, card: &str, button: &str) {
    let is_there = is_inside(ui, card);
    click_the(ui, button, is_there);
}

/// Everything the window says anywhere.
fn said(ui: &mut Ui) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    for element in ui.elements() {
        let texts = [element.label(), element.description(), element.value(), element.placeholder()];
        said.extend(texts.into_iter().flatten().map(str::to_owned));
    }
    said
}

#[gpui_kit::test]
fn the_language_changes_at_once_everywhere(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    common::place::write(&path, "a.txt", "two\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    let core = core(&model, &mut ui);
    let look = |ui: &mut Ui| {
        let mut all = Vec::new();
        for tab in [
            SettingsTab::Profile,
            SettingsTab::General,
            SettingsTab::Edit,
            SettingsTab::Tools,
            SettingsTab::Ai,
            SettingsTab::Integrations,
        ] {
            show(ui, tab);
            wait(ui.cx, 100); // what a tab asks the core for
            all.push(said(ui));
        }
        ui.press("escape");
        ui.press("ctrl-f");
        all.push(said(ui));
        ui.press("escape");
        all
    };
    show(&mut ui, SettingsTab::General);
    choose(&mut ui, "Language", "Español");
    assert_eq!(ui.focused(), ["Idioma"], "the keyboard stays there");
    becomes(&mut ui, "it is saved", || stored(&core).locale.as_deref() == Some("es"));
    let changed = look(&mut ui);
    ui.press("escape");
    // One that has never spoken another language.
    let (mut other, model) = start(&place, &[&path], ui.cx);
    let core = self::core(&model, &mut other);
    let fresh = look(&mut other);
    for (changed, fresh) in changed.iter().zip(&fresh) {
        assert_eq!(changed, fresh);
    }

    show(&mut other, SettingsTab::General);
    choose(&mut other, "Idioma", "Automático");
    becomes(&mut other, "it follows Windows again", || stored(&core).locale.is_none());
}

#[gpui_kit::test]
fn minutes_that_are_not_in_the_list_stay(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::General, cx);
    const EVERY: &str = "Check for new commits, pull requests and issues";
    let usual = ["Every minute", "Every 2 minutes", "Every 5 minutes", "Every 10 minutes"];
    let rest = ["Every 15 minutes", "Every 30 minutes", "Every 60 minutes", "Never"];
    assert_eq!(options(&mut ui, EVERY), [&usual[..], &rest[..]].concat());
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(|ui| ui.sync.minutes = 7, cx)));
    assert_eq!(value(&mut ui, EVERY), "Every 7 minutes");
    let with = [&usual[..3], &["Every 7 minutes"], &usual[3..], &rest[..]].concat();
    assert_eq!(options(&mut ui, EVERY), with);
    const OFF: &str = "GitGud does not look for news";
    assert!(!text(&mut ui).contains(OFF));
    choose(&mut ui, EVERY, "Never");
    becomes(&mut ui, "it is saved", || stored(&core).sync.minutes == 0);
    assert_eq!(options(&mut ui, EVERY), [&usual[..], &rest[..]].concat());
}

#[gpui_kit::test]
fn four_questions_can_be_switched_off(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Edit, cx);
    let questions = [
        "Force-deleting an unmerged branch on the remote",
        "Committing on a detached HEAD",
        "Amending the last commit",
        "Committing to main / master",
    ];
    assert_eq!(
        questions.map(|one| ui.find(one).checked()),
        [Some(true), Some(true), Some(true), Some(false)]
    );
    for question in questions {
        ui.click(question);
    }
    becomes(&mut ui, "all are saved", || {
        let ask = stored(&core).confirm;
        (ask.delete_remote_force, ask.detached_head_commit, ask.amend, ask.default_branch_commit)
            == (false, false, false, true)
    });
    assert_eq!(ui.find(questions[3]).checked(), Some(true));

    show(&mut ui, SettingsTab::General);
    for news in ["New commits for the current branch", "New pull requests", "New issues"] {
        assert_eq!(ui.find(news).checked(), Some(true));
        ui.click(news);
    }
    ui.click("Show author pictures (looked up on gravatar.com)");
    choose(&mut ui, "Author date", "Absolute");
    becomes(&mut ui, "these too", || {
        let ui = stored(&core);
        !ui.notify.commits
            && !ui.notify.pulls
            && !ui.notify.issues
            && !ui.display.graph_avatars
            && ui.display.author_date == "absolute"
    });
}

#[gpui_kit::test]
fn shells_that_exist_are_offered_and_an_own_one_can_be_typed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at(&place, SettingsTab::Tools, cx);
    let shells = gud_app::external::list_shells().unwrap();
    shows(&mut ui, "they are looked for", |ui| value(ui, "Shell").contains("detected"));
    let mut wanted = vec![match &shells.default {
        Some(program) => format!("Auto (detected: {program})"),
        None => "Auto (detected)".into(),
    }];
    wanted.extend(shells.candidates.iter().map(|one| match one.on_path {
        true => one.label.clone(),
        false => format!("{} (not found)", one.label),
    }));
    wanted.push("Custom…".into());
    assert_eq!(options(&mut ui, "Shell"), wanted);
    assert!(!ui.has("Program"));

    choose(&mut ui, "Shell", "Command Prompt");
    becomes(&mut ui, "it is saved", || stored(&core).terminal_shell.as_deref() == Some("cmd.exe"));
    choose(&mut ui, "Shell", "Custom…");
    assert_eq!(value(&mut ui, "Program"), "");
    assert_eq!(stored(&core).terminal_shell.as_deref(), Some("cmd.exe"), "nothing is typed yet");
    fill(&mut ui, "Program", r"C:\tools\nu.exe");
    ui.press("enter");
    becomes(&mut ui, "it is saved", || stored(&core).terminal_shell.as_deref() == Some(r"C:\tools\nu.exe"));
    assert_eq!(value(&mut ui, "Shell"), "Custom…");

    // It is known again when the page is opened later.
    show(&mut ui, SettingsTab::Edit);
    show(&mut ui, SettingsTab::Tools);
    shows(&mut ui, "it is there", |ui| ui.has("Program"));
    assert_eq!(value(&mut ui, "Program"), r"C:\tools\nu.exe");
    choose(&mut ui, "Shell", &wanted[0]);
    becomes(&mut ui, "the usual one", || stored(&core).terminal_shell.is_none());
    assert!(!ui.has("Program") && errors(&mut ui).is_empty());
    drop(model);
}

#[gpui_kit::test]
fn a_missing_editor_is_said(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Tools, cx);
    let hint = match core.resolve_editor().unwrap() {
        Some(_) => "Auto: VS Code (`code`) found on PATH.",
        None => "Auto: VS Code not found on PATH — install it or pick Custom….",
    };
    shows(&mut ui, "it is looked for", |ui| text(ui).contains(hint));
    fill(&mut ui, "External editor", "notepad.exe");
    ui.press("enter");
    becomes(&mut ui, "it is saved", || stored(&core).external_editor.as_deref() == Some("notepad.exe"));
    assert!(!text(&mut ui).contains("VS Code not found") && !text(&mut ui).contains("found on PATH"));
    fill(&mut ui, "External editor", "");
    ui.press("enter");
    shows(&mut ui, "it is looked for again", |ui| text(ui).contains(hint));
    assert_eq!(stored(&core).external_editor, None);
    for (label, of) in [("Merge tool", 0), ("Diff tool", 1)] {
        fill(&mut ui, label, "kdiff3");
        ui.press("enter");
        becomes(&mut ui, "it is saved", || {
            let tools = stored(&core).tools;
            [tools.merge_tool, tools.diff_tool][of].as_deref() == Some("kdiff3")
        });
    }
}

fn editors(core: &Core) -> Vec<(String, String)> {
    stored(core).editor_profiles.into_iter().map(|one| (one.name, one.program)).collect()
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter().map(|(name, program)| ((*name).into(), (*program).into())).collect()
}

/// Presses a button of this row of editors.
fn row_button(ui: &mut Ui, label: &str, row: usize) {
    let buttons = ui.elements().into_iter().filter(|one| one.label() == Some(label));
    let at = buttons.map(|one| one.bounds().center()).collect::<Vec<_>>()[row];
    ui.click_at(at);
}

#[gpui_kit::test]
fn editors_are_added_ordered_and_removed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Tools, cx);
    for (name, program) in [("Code", "code.cmd"), ("Vim", "gvim.exe"), ("Zed", "zed.exe")] {
        let before = editors(&core).len();
        ui.click("Add editor");
        assert_eq!(ui.focused(), [format!("Name {}", before + 1)]);
        assert_eq!(ui.find("Add editor").disabled(), Some(true));
        ui.write(name);
        ui.press("tab");
        assert_eq!(ui.focused(), [format!("Program {}", before + 1)], "the row stays the same one");
        ui.write(program);
        ui.press("enter");
        becomes(&mut ui, "it is saved", || {
            editors(&core).last().is_some_and(|one| one == &pairs(&[(name, program)])[0])
        });
    }
    row_button(&mut ui, "Move up", 2);
    becomes(&mut ui, "it moved", || {
        editors(&core) == pairs(&[("Code", "code.cmd"), ("Zed", "zed.exe"), ("Vim", "gvim.exe")])
    });
    assert_eq!(value(&mut ui, "Name 2"), "Zed");
    row_button(&mut ui, "Move down", 0);
    becomes(&mut ui, "it moved", || editors(&core)[0].0 == "Zed" && editors(&core)[1].0 == "Code");
    // What is typed in one row is saved, and only that one is removed.
    fill(&mut ui, "Name 3", "Neovim");
    row_button(&mut ui, "Remove", 1);
    becomes(&mut ui, "one is gone", || {
        editors(&core) == pairs(&[("Zed", "zed.exe"), ("Neovim", "gvim.exe")])
    });
    assert!(!ui.has("Name 3"));
}

#[gpui_kit::test]
fn an_empty_editor_is_not_saved(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at(&place, SettingsTab::Tools, cx);
    ui.click("Add editor");
    ui.press("tab");
    ui.press("tab");
    ui.press("enter"); // Remove
    assert!(!ui.has("Name 1") && editors(&core).is_empty());
    ui.click("Add editor");
    ui.write("   ");
    ui.press("enter");
    show(&mut ui, SettingsTab::Edit);
    show(&mut ui, SettingsTab::Tools);
    wait(ui.cx, 50);
    assert!(!ui.has("Name 1") && editors(&core).is_empty());
    // Emptied, one is gone.
    ui.click("Add editor");
    ui.write("Code");
    ui.press("enter");
    becomes(&mut ui, "it is saved", || editors(&core) == pairs(&[("Code", "")]));
    fill(&mut ui, "Name 1", "");
    ui.press("enter");
    becomes(&mut ui, "it is gone", || editors(&core).is_empty());
    assert!(!ui.has("Name 1"));
}

#[gpui_kit::test]
fn updates_show_what_they_do(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let feed = Feed::serve().unwrap();
    let (mut ui, _, core) = at(&place, SettingsTab::General, cx);
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    let pretend = |info| UpdateInfo { installable: INSTALLED.load(Ordering::Relaxed), ..info };
    core.use_updater(feed.updater("1.5.0"), pretend);
    feed.go_back(true);
    let version = env!("CARGO_PKG_VERSION");
    let is_latest = format!("Up to date (v{version}).");
    shows(&mut ui, "the version, before the first look too", |ui| text(ui).contains(&is_latest));

    const LOOK: &str = "Check for updates";
    feed.go_offline(true);
    let at = ui.find(LOOK).bounds().center();
    let while_it_looks = ui.with(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
        // The answer cannot come between.
        window.render_frame(cx);
        window.find_by_label(LOOK).disabled()
    });
    assert_eq!(while_it_looks, Some(true));
    shows(&mut ui, "it can be tried again", |ui| ui.find(LOOK).disabled() != Some(true));
    assert_eq!(errors(&mut ui).len(), 1, "it failed");
    feed.go_offline(false);
    ui.click(LOOK);
    toast(&mut ui, &format!("You're on the latest version (v{version})."));
    assert!(!ui.has("What is new"));

    // A copy that was not installed gets it from the page.
    feed.go_back(false);
    ui.click(LOOK);
    shows(&mut ui, "the version", |ui| ui.has("Download v2.0.0"));
    assert!(!ui.has("What is new") && !text(&mut ui).contains("Up to date"));
    let page = "https://github.com/WoozChucky/GitGud/releases/tag/v2.0.0";
    ui.click("Download v2.0.0");
    shows(&mut ui, "the page", |ui| ui.opened() == [page]);

    INSTALLED.store(true, Ordering::Relaxed);
    ui.click(LOOK);
    shows(&mut ui, "what is new", |ui| ui.has("What is new"));
    ui.click("What is new");
    shows(&mut ui, "the page", |ui| ui.opened() == [page]);
    feed.hold(true);
    ui.click("Install v2.0.0");
    let is_half = |one: &ElementSnapshot| {
        one.label() == Some("Downloading update… 48%") && one.disabled() == Some(true)
    };
    // The status bar has it too.
    shows(&mut ui, "how far it is", |ui| ui.elements().iter().filter(|one| is_half(one)).count() == 2);
    feed.hold(false);
    shows(&mut ui, "the question", |ui| ui.has("GitGud v2.0.0 is ready"));
    ui.press("escape");
    assert!(ui.has("Install v2.0.0"));
}

#[gpui_kit::test]
fn the_folder_of_the_log_opens(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, _) = at(&place, SettingsTab::General, cx);
    let folder = place.path("config/logs");
    assert!(!std::path::Path::new(&folder).exists());
    ui.click("Open the folder");
    becomes(&mut ui, "it is made when there was none", || std::path::Path::new(&folder).is_dir());
    // And when it cannot be: that is said.
    std::fs::remove_dir(&folder).unwrap();
    std::fs::write(&folder, "").unwrap();
    ui.click("Open the folder");
    shows(&mut ui, "why not", |ui| errors(ui).iter().any(|error| error.starts_with("cannot open")));
}

// ---- the AI ----

const KEY: &str = "sk-only-a-test";

fn ai(core: &Core) -> gud_app::ai::AiConfigView {
    core.ai_get_config(active(core)).unwrap()
}

fn providers(core: &Core) -> Vec<String> {
    ai(core).providers.into_iter().map(|one| one.name).collect()
}

/// The page once it knows what is stored.
fn at_ai<'a>(place: &Place, cx: &'a mut TestAppContext) -> (Ui<'a>, Entity<AppModel>, Core) {
    let (mut ui, model, core) = at(place, SettingsTab::Ai, cx);
    shows(&mut ui, "what is stored", |ui| ui.has("Active provider"));
    (ui, model, core)
}

/// Sends the form that is open.
fn send(ui: &mut Ui, button: &str) {
    click_last(ui, button);
    until(ui.cx, "the form is gone", |cx| !cx.update(|cx| gitgud_native::overlay::is_open(cx)));
    ui.with(|_, _| ());
}

#[gpui_kit::test]
fn a_preset_fills_the_form(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at_ai(&place, cx);
    for (preset, name, url, models) in [
        ("OpenAI", "openai", "https://api.openai.com/v1", "gpt-4o-mini, gpt-4o"),
        ("Ollama", "ollama", "http://localhost:11434/v1", "llama3.1, qwen2.5-coder"),
        ("LM Studio", "lmstudio", "http://localhost:1234/v1", ""),
    ] {
        ui.click(preset);
        assert_eq!(ui.focused(), ["Name"]);
        let all = ["Name", "Base URL", "Models", "Default model"].map(|label| value(&mut ui, label));
        assert_eq!(all, [name, url, models, ""], "{preset}");
        ui.press("escape");
    }
    assert_eq!(providers(&core), [""; 0], "nothing is saved without a yes");
}

#[gpui_kit::test]
fn the_first_provider_is_used(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at_ai(&place, cx);
    assert_eq!(value(&mut ui, "Active provider"), "(none — AI disabled)");
    ui.click("Add provider");
    assert_eq!(ui.find("Save").disabled(), Some(true), "a name and an address are needed");
    ui.write(" mine ");
    fill(&mut ui, "Base URL", "ftp://localhost");
    ui.click("Save");
    shows(&mut ui, "why not", |ui| text(ui).contains("provider needs a name and an http"));
    assert_eq!(value(&mut ui, "Name"), " mine ", "what was typed stays");
    fill(&mut ui, "Base URL", "http://localhost:9/v1");
    fill(&mut ui, "Models", " small, , large ");
    fill(&mut ui, "Default model", "large");
    send(&mut ui, "Save");
    let saved = ai(&core);
    assert_eq!(saved.active.as_deref(), Some("mine"));
    let one = &saved.providers[0];
    assert_eq!((one.name.as_str(), one.default_model.as_deref()), ("mine", Some("large")));
    assert_eq!(one.models, ["small", "large"]);
    assert_eq!(value(&mut ui, "Active provider"), "mine");
    let known = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.ai().map(str::to_owned));
    assert_eq!(known(&mut ui).as_deref(), Some("mine"), "the other pages offer it at once");

    // Another one does not take its place, neither in use nor under its name.
    ui.click("Ollama");
    send(&mut ui, "Save");
    assert_eq!(
        (providers(&core), known(&mut ui)),
        (vec!["mine".into(), "ollama".into()], Some("mine".into()))
    );
    ui.click("Ollama");
    fill(&mut ui, "Base URL", "http://localhost:1/v1");
    ui.click("Save");
    shows(&mut ui, "the name is taken", |ui| text(ui).contains("There is a provider named ollama already"));
    ui.press("escape");
    assert_eq!(ai(&core).providers[1].base_url, "http://localhost:11434/v1");
    choose(&mut ui, "Active provider", "(none — AI disabled)");
    becomes(&mut ui, "none is used", || ai(&core).active.is_none());
    assert_eq!(known(&mut ui), None);
}

#[gpui_kit::test]
fn a_saved_key_is_never_shown_and_stays_when_the_field_is_empty(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    ui.click("API key");
    ui.write(KEY);
    assert!(!text(&mut ui).contains(KEY) && !said(&mut ui).join("\n").contains(KEY));
    send(&mut ui, "Save");
    let stored = || Vault::new("default").ai_key("openai");
    assert_eq!(stored().as_deref(), Some(KEY));
    shows(&mut ui, "that there is one", |ui| ui.has("openai"));

    click_card(&mut ui, "openai", "Edit");
    assert!(ui.has("Edit openai") && !ui.has("Name"), "it keeps its name");
    assert!(text(&mut ui).contains("Leave empty to keep the stored key."));
    assert!(!text(&mut ui).contains(KEY));
    assert_eq!(ui.find("API key").role(), Some(Role::PasswordInput));
    assert_eq!(ui.find("API key").value().unwrap_or_default(), "");
    fill(&mut ui, "Base URL", "https://api.openai.com/v2");
    send(&mut ui, "Save");
    let address = || ai(&core).providers.remove(0).base_url;
    assert_eq!((stored().as_deref(), address().as_str()), (Some(KEY), "https://api.openai.com/v2"));
    // Another server does not get it.
    click_card(&mut ui, "openai", "Edit");
    fill(&mut ui, "Base URL", "http://localhost:9/v1");
    click_last(&mut ui, "Save");
    shows(&mut ui, "why not", |ui| text(ui).contains("Type the key for the new server."));
    assert_eq!((stored().as_deref(), address().as_str()), (Some(KEY), "https://api.openai.com/v2"));
    ui.click("API key");
    ui.write("another");
    send(&mut ui, "Save");
    assert_eq!((stored().as_deref(), address().as_str()), (Some("another"), "http://localhost:9/v1"));
    for file in std::fs::read_dir(place.path("config")).unwrap().flatten() {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        assert!(!text.contains(KEY) && !text.contains("another"), "{:?}", file.path());
    }
}

/// A folder that is opened meanwhile takes the place of the settings, but not
/// of the form.
#[gpui_kit::test]
fn a_form_counts_also_when_its_page_is_gone(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let repo = place.repo("shop");
    let (mut ui, model, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    ui.click("API key");
    ui.write(KEY);
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&repo, cx)));
    until(ui.cx, "it is open", |cx| model.read_with(cx, |model, _| model.tabs().active().is_some()));
    wait(ui.cx, 100);
    let lock = locked(&place, "config/settings.toml");
    click_last(&mut ui, "Save");
    shows(&mut ui, "why not", |ui| ui.elements().iter().any(|one| one.role() == Some(Role::Alert)));
    drop(lock);
    send(&mut ui, "Save");
    assert_eq!(providers(&core), ["openai"]);
    assert_eq!(Vault::new("default").ai_key("openai").as_deref(), Some(KEY));
    let known = model.read_with(ui.cx, |model, _| model.ai().map(str::to_owned));
    assert_eq!(known.as_deref(), Some("openai"), "the pages offer it");

    // The same for a question that was answered with yes.
    show(&mut ui, SettingsTab::Ai);
    shows(&mut ui, "the page", |ui| ui.has("openai"));
    click_card(&mut ui, "openai", "Remove");
    ui.with(|_, cx| model.update(cx, |model, cx| model.close_settings(cx)));
    agree(&mut ui, "Remove");
    becomes(&mut ui, "it is gone", || providers(&core).is_empty());
}

/// Windows keeps one key for both.
#[gpui_kit::test]
fn names_that_differ_only_in_capital_letters_are_refused(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    // There can be two from before.
    let two = |s: &mut Settings| {
        for name in ["openai", "OpenAI"] {
            s.ai.providers.push(ProviderConfig {
                name: name.into(),
                base_url: "https://ai.example.com/v1".into(),
                models: Vec::new(),
                default_model: None,
            });
        }
    };
    Settings::load().unwrap().change(two).unwrap();
    Vault::new("default").set_ai_key("openai", KEY).unwrap();
    let (mut ui, _, core) = at_ai(&place, cx);
    let shared = "Shares one key with OpenAI, because Windows does not tell the two names apart.";
    assert!(text(&mut ui).contains(shared));
    click_card(&mut ui, "openai", "Remove");
    assert!(text(&mut ui).contains("OpenAI has the same one, so type it again there."));
    agree(&mut ui, "Remove");
    becomes(&mut ui, "it is gone", || providers(&core) == ["OpenAI"]);
    shows(&mut ui, "nothing is shared any more", |ui| !text(ui).contains("Shares one key"));
    assert_eq!(Vault::new("default").ai_key("OpenAI"), None);

    ui.click("Add provider");
    ui.write("openai");
    fill(&mut ui, "Base URL", "http://localhost:9/v1");
    click_last(&mut ui, "Save");
    shows(&mut ui, "why not", |ui| text(ui).contains("Windows would keep one key for both"));
    assert_eq!(value(&mut ui, "Name"), "openai", "what was typed stays");
    ui.press("escape");
    assert_eq!(providers(&core), ["OpenAI"]);
}

#[gpui_kit::test]
fn an_address_with_a_password_is_refused(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    const WHY: &str = "Leave out what stands before the @.";
    click_card(&mut ui, "gitlab", "Server…");
    ui.write("https://ada:hunter2@git.example.com");
    ui.press("enter");
    shows(&mut ui, "why not", |ui| errors(ui).iter().any(|error| error.contains(WHY)));
    assert_eq!(core.hosting_servers(active(&core)).unwrap().gitlab, None);
    assert!(!text(&mut ui).contains("hunter2"));
    show(&mut ui, SettingsTab::Ai);
    shows(&mut ui, "the page", |ui| ui.has("Active provider"));
    ui.click("OpenAI");
    fill(&mut ui, "Base URL", "https://ada:hunter2@ai.example.com/v1");
    click_last(&mut ui, "Save");
    shows(&mut ui, "why not", |ui| text(ui).matches(WHY).count() > 1);
    assert_eq!(providers(&core), [""; 0]);
}

/// The answer to one choice does not bring back what the next one replaced.
#[gpui_kit::test]
fn two_quick_choices_both_stay(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    send(&mut ui, "Save");
    let (commit, explain) = ("Commit-message model override", "Explain model override");
    let first = Turn::take(&core);
    choose(&mut ui, commit, "gpt-4o");
    let second = Turn::take(&core);
    choose(&mut ui, explain, "gpt-4o-mini");
    let both = |ui: &mut Ui| (value(ui, commit), value(ui, explain));
    first.end(&mut ui);
    assert_eq!(both(&mut ui), ("gpt-4o".into(), "gpt-4o-mini".into()));
    second.end(&mut ui);
    assert_eq!(both(&mut ui), ("gpt-4o".into(), "gpt-4o-mini".into()));
}

#[gpui_kit::test]
fn the_ai_of_another_profile_is_not_offered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    send(&mut ui, "Save");
    choose(&mut ui, "Active provider", "(none — AI disabled)");
    becomes(&mut ui, "none is used", || ai(&core).active.is_none());
    new_profile(&mut ui, &model, "Work");
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    core.ai_set_active(active(&core), None).unwrap();
    show(&mut ui, SettingsTab::Edit);
    show(&mut ui, SettingsTab::Ai);
    shows(&mut ui, "the page", |ui| ui.has("Active provider"));
    let choose = |ui: &mut Ui| choose(ui, "Active provider", "openai");
    switches_at_once(&mut ui, &model, &core, ("work", "Work"), choose);
    assert_eq!(model.read_with(ui.cx, |model, _| model.ai().map(str::to_owned)), None);
    shows(&mut ui, "the page of that one", |ui| ui.has("Active provider"));
    assert_eq!(value(&mut ui, "Active provider"), "(none — AI disabled)");
    core.switch_profile("default".into()).unwrap();
    assert_eq!(ai(&core).active.as_deref(), Some("openai"), "it was meant for this one");
}

#[gpui_kit::test]
fn each_task_can_have_its_own_model(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    send(&mut ui, "Save");
    ui.click("Ollama");
    send(&mut ui, "Save");
    let (commit, explain) = ("Commit-message model override", "Explain model override");
    assert_eq!(options(&mut ui, commit), ["(provider default)", "gpt-4o-mini", "gpt-4o"]);
    choose(&mut ui, commit, "gpt-4o");
    choose(&mut ui, explain, "gpt-4o-mini");
    becomes(&mut ui, "both are saved", || {
        let ai = ai(&core);
        (ai.commit_message_model.as_deref(), ai.explain_model.as_deref())
            == (Some("gpt-4o"), Some("gpt-4o-mini"))
    });
    wait(ui.cx, 50);
    assert_eq!(
        (value(&mut ui, commit).as_str(), value(&mut ui, explain).as_str()),
        ("gpt-4o", "gpt-4o-mini")
    );
    // One that the provider does not name stays, and says so.
    choose(&mut ui, "Active provider", "ollama");
    shows(&mut ui, "the others", |ui| value(ui, commit) == "gpt-4o (custom)");
    assert_eq!(
        options(&mut ui, commit),
        ["(provider default)", "llama3.1", "qwen2.5-coder", "gpt-4o (custom)"]
    );
    choose(&mut ui, commit, "(provider default)");
    becomes(&mut ui, "none", || ai(&core).commit_message_model.is_none());
}

#[gpui_kit::test]
fn the_instructions_keep_their_lines(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at_ai(&place, cx);
    const FIELD: &str = "Instructions (appended to every prompt)";
    ui.click(FIELD);
    ui.write("Short.");
    ui.press("enter");
    ui.write("Plain. ");
    // A choice right after it does not take the text away.
    ui.click("Active provider");
    ui.press("escape");
    becomes(&mut ui, "it is saved", || ai(&core).user_instructions == "Short.\nPlain.");
    assert_eq!(value(&mut ui, FIELD), "Short.\nPlain.");

    // What cannot be saved is not lost.
    let lock = locked(&place, "config/settings.toml");
    ui.click(FIELD);
    ui.press("ctrl-end");
    ui.write(" It took ten minutes.");
    ui.press("tab");
    shows(&mut ui, "why not", |ui| ui.elements().iter().any(|one| one.role() == Some(Role::Alert)));
    assert_eq!(value(&mut ui, FIELD), "Short.\nPlain. It took ten minutes.");
    drop(lock);
    fill(&mut ui, FIELD, "Short.\nPlain.");
    ui.press("tab");
    becomes(&mut ui, "it is saved", || ai(&core).user_instructions == "Short.\nPlain.");

    // Closing the page saves what was typed, another profile does not.
    ui.click(FIELD);
    ui.press("ctrl-end");
    ui.write(" Always.");
    ui.with(|_, cx| model.update(cx, |model, cx| model.close_settings(cx)));
    becomes(&mut ui, "it is saved", || ai(&core).user_instructions == "Short.\nPlain. Always.");
    show(&mut ui, SettingsTab::Ai);
    shows(&mut ui, "it is there", |ui| ui.has(FIELD) && value(ui, FIELD).ends_with("Always."));
    ui.click(FIELD);
    ui.write("Half");
    new_profile(&mut ui, &model, "Work");
    shows(&mut ui, "the page of that one", |ui| ui.has(FIELD));
    let copied = ai(&core).user_instructions;
    assert_eq!((value(&mut ui, FIELD).as_str(), copied.contains("Half")), (copied.as_str(), false));
}

#[gpui_kit::test]
fn deleting_the_active_one_leaves_none(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, model, core) = at_ai(&place, cx);
    ui.click("OpenAI");
    ui.click("API key");
    ui.write(KEY);
    send(&mut ui, "Save");
    click_card(&mut ui, "openai", "Remove");
    assert!(ui.has("Remove openai?"));
    ui.press("escape");
    wait(ui.cx, 50);
    assert_eq!(providers(&core), ["openai"]);
    click_card(&mut ui, "openai", "Remove");
    ui.press("tab");
    ui.tab_to("Remove");
    ui.press("enter");
    until(ui.cx, "it is gone", |cx| model.read_with(cx, |model, _| model.ai().is_none()));
    ui.with(|_, _| ());
    assert_eq!((providers(&core).len(), Vault::new("default").ai_key("openai")), (0, None));
    assert_eq!(value(&mut ui, "Active provider"), "(none — AI disabled)");
}

// ---- the accounts ----

const TOKEN: &str = "only-a-test-token";

/// The page once it knows what is connected, with every service at `host`.
fn at_accounts<'a>(
    place: &Place,
    host: &Host,
    open: &[&str],
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<AppModel>, Core) {
    set_addresses(host.addresses());
    let (mut ui, model) = start(place, open, cx);
    ui.resize(1000., 1600.);
    show(&mut ui, SettingsTab::Integrations);
    shows(&mut ui, "what is connected", |ui| ui.has("GitHub"));
    let core = core(&model, &mut ui);
    (ui, model, core)
}

/// What the card of a service says.
fn about(ui: &mut Ui, service: &str) -> String {
    ui.find(service).description().unwrap_or_default().replace('\u{a0}', " ")
}

fn token(provider: &str) -> Option<String> {
    Vault::new("default").token(provider)
}

fn toast(ui: &mut Ui, text: &str) {
    shows(ui, text, |ui| self::text(ui).contains(text));
}

fn own_servers(host: &Host) {
    let mut settings = Settings::load().unwrap();
    let address = Some(host.address().to_owned());
    settings.change(|s| s.hosting.github_base_url = address.clone()).unwrap();
    settings.change(|s| s.hosting.gitlab_base_url = address).unwrap();
}

#[gpui_kit::test]
fn each_service_is_connected_with_its_own_fields(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    host.answers("GET", "/api/v3/user", 200, json!({ "login": "ada" }));
    host.answers("GET", "/api/v4/user", 200, json!({ "username": "ada" }));
    host.answers("GET", "/bitbucket/user", 200, json!({ "display_name": "ada" }));
    host.answers("GET", "/codeberg/user", 200, json!({ "login": "ada" }));
    host.answers(
        "GET",
        "/azure/contoso/_apis/connectionData",
        200,
        json!({ "user": { "displayName": "ada" } }),
    );
    host.answers("GET", "/rest/api/2/myself", 200, json!({ "name": "ada" }));
    host.answers("GET", "/trello/members/me", 200, json!({ "username": "ada" }));
    own_servers(&host);
    // The organization is that of what is open.
    let repo = place.repo("shop");
    git(&repo, &["remote", "add", "origin", "https://dev.azure.com/contoso/project/_git/shop"]);
    let (mut ui, _, core) = at_accounts(&place, &host, &[&repo], cx);
    for (id, name, provider, label, page) in [
        ("github", "GitHub", "github", "Personal access token", "https://github.com/settings/tokens"),
        (
            "gitlab",
            "GitLab",
            "gitlab",
            "Personal access token",
            "https://gitlab.com/-/user_settings/personal_access_tokens",
        ),
        (
            "bitbucket",
            "Bitbucket",
            "bitbucket",
            "API token",
            "https://id.atlassian.com/manage-profile/security/api-tokens",
        ),
        (
            "azure",
            "Azure DevOps",
            "azure-devops",
            "Personal access token",
            "https://dev.azure.com/contoso/_usersSettings/tokens",
        ),
        (
            "codeberg",
            "Codeberg",
            "codeberg",
            "Access token",
            "https://codeberg.org/user/settings/applications",
        ),
        (
            "jira",
            "Jira",
            "jira",
            "API token or personal access token",
            "https://id.atlassian.com/manage-profile/security/api-tokens",
        ),
        ("trello", "Trello", "trello", "User token", "https://trello.com/app-key"),
    ] {
        assert!(about(&mut ui, name).starts_with("Not connected."), "{name}");
        click_card(&mut ui, id, "Connect");
        let title = format!("Connect to {name}");
        shows(&mut ui, &title, |ui| ui.has(&title));
        match id {
            "azure" => assert_eq!(value(&mut ui, "Organization"), "contoso"),
            "jira" => {
                fill(&mut ui, "Site URL", host.address());
                fill(&mut ui, "Account email", "ada@example.com");
            }
            "trello" => fill(&mut ui, "API key", "the-key"),
            _ => {}
        }
        assert_eq!(ui.find(label).role(), Some(Role::PasswordInput));
        let create = ui.elements().into_iter().filter_map(|one| one.label().map(str::to_owned));
        let create =
            { create }.find(|label| label.starts_with("Create a") || label.starts_with("Get an")).unwrap();
        ui.opened();
        ui.click(&create);
        until(ui.cx, "the page for tokens", |_| true);
        shows(&mut ui, "the page for tokens", |ui| ui.opened() == [page]);
        ui.click(label);
        ui.write(&format!(" {TOKEN} "));
        assert!(!text(&mut ui).contains(TOKEN));
        send(&mut ui, "Connect");
        toast(&mut ui, &format!("Connected to {name} as ada."));
        shows(&mut ui, name, |ui| about(ui, name).starts_with("Connected"));
        assert_eq!(token(provider).as_deref(), Some(TOKEN), "{name}");
        assert!(!text(&mut ui).contains(TOKEN));
    }
    assert_eq!(about(&mut ui, "Jira"), format!("Connected · {}", host.address()));
    assert_eq!(core.jira_status(active(&core)).unwrap().email.as_deref(), Some("ada@example.com"));
    assert_eq!(core.trello_status(active(&core)).unwrap().api_key.as_deref(), Some("the-key"));
    assert_eq!(core.azure_organization(active(&core)).unwrap().as_deref(), Some("contoso"));
}

#[gpui_kit::test]
fn a_token_that_is_refused_stays_out_of_the_error(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    // It says what it was sent.
    let body = json!({ "message": format!("bad {TOKEN} for the-key") });
    host.answers("GET", "/codeberg/user", 422, body.clone());
    host.answers("GET", "/trello/members/me", 422, body);
    let (mut ui, _, _) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "codeberg", "Connect");
    ui.write(TOKEN);
    click_last(&mut ui, "Connect");
    shows(&mut ui, "why not", |ui| text(ui).contains("bad … for the-key"));
    assert!(!text(&mut ui).contains(TOKEN));
    assert!(errors(&mut ui).is_empty());
    assert_eq!(token("codeberg"), None);
    // What was typed is still there: another answer is enough.
    host.answers("GET", "/codeberg/user", 200, json!({ "login": "ada" }));
    send(&mut ui, "Connect");
    shows(&mut ui, "it is connected", |ui| about(ui, "Codeberg") == "Connected");
    assert_eq!(token("codeberg").as_deref(), Some(TOKEN));

    click_card(&mut ui, "trello", "Connect");
    ui.write("the-key");
    ui.click("User token");
    ui.write(TOKEN);
    click_last(&mut ui, "Connect");
    shows(&mut ui, "why not", |ui| text(ui).contains("bad … for …"));
}

#[gpui_kit::test]
fn the_sidebar_knows_at_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    host.answers("GET", "/codeberg/user", 200, json!({ "login": "ada" }));
    let (mut ui, model, _) = at_accounts(&place, &host, &[], cx);
    let revision = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.revision());
    let before = revision(&mut ui);
    click_card(&mut ui, "codeberg", "Connect");
    ui.write(TOKEN);
    send(&mut ui, "Connect");
    assert_eq!(revision(&mut ui), before + 1);
    shows(&mut ui, "it is connected", |ui| about(ui, "Codeberg") == "Connected");
    click_card(&mut ui, "codeberg", "Disconnect");
    ui.press("tab");
    ui.tab_to("Disconnect");
    ui.press("enter");
    shows(&mut ui, "it is not any more", |ui| about(ui, "Codeberg") == "Not connected.");
    assert_eq!(revision(&mut ui), before + 2);
}

#[gpui_kit::test]
fn disconnecting_asks(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "trello");
    let (mut ui, _, _) = at_accounts(&place, &host, &[], cx);
    assert!(!ui.has("Clone…"), "nothing to clone there");
    click_card(&mut ui, "trello", "Disconnect");
    assert!(ui.has("Disconnect Trello?"));
    assert!(text(&mut ui).contains("The stored token is deleted from this PC."));
    ui.press("escape");
    wait(ui.cx, 50);
    assert_eq!(token("trello").as_deref(), Some("the-token"));
    click_card(&mut ui, "trello", "Disconnect");
    ui.press("tab");
    ui.tab_to("Disconnect");
    ui.press("enter");
    shows(&mut ui, "it is gone", |ui| about(ui, "Trello") == "Not connected.");
    assert_eq!(token("trello"), None);
}

/// The page may be older than the accounts, and the store may not answer.
#[gpui_kit::test]
fn a_disconnect_that_fails_is_said(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "codeberg");
    place.connected_to(&host, "gitlab");
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    let stuck = Stuck::now();
    click_card(&mut ui, "codeberg", "Disconnect");
    agree(&mut ui, "Disconnect");
    shows(&mut ui, "why not", |ui| errors(ui).len() == 1);
    // Another server would get this token.
    click_card(&mut ui, "gitlab", "Server…");
    ui.press("ctrl-a");
    ui.write("https://git.example.com");
    ui.press("enter");
    shows(&mut ui, "the question", |ui| ui.has("Change the server of GitLab?"));
    agree(&mut ui, "Continue");
    wait(ui.cx, 100);
    assert_eq!(core.hosting_servers(active(&core)).unwrap().gitlab.as_deref(), Some(host.address()));
    drop(stuck);
    assert_eq!((token("codeberg").is_some(), token("gitlab").is_some()), (true, true));

    // One that is gone already is what was wanted.
    Vault::new("default").delete_token("codeberg").unwrap();
    let before = errors(&mut ui).len();
    click_card(&mut ui, "codeberg", "Disconnect");
    agree(&mut ui, "Disconnect");
    shows(&mut ui, "it is gone", |ui| about(ui, "Codeberg") == "Not connected.");
    assert_eq!(errors(&mut ui).len(), before);
}

#[gpui_kit::test]
fn accounts_that_cannot_be_loaded_say_why(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let (mut ui, model, core) = at_accounts(&place, &host, &[], cx);
    new_profile(&mut ui, &model, "Work");
    show(&mut ui, SettingsTab::Edit);
    // As in the moment before the window knows of it.
    core.switch_profile("default".into()).unwrap();
    show(&mut ui, SettingsTab::Integrations);
    shows(&mut ui, "why not", |ui| text(ui).contains("because another profile is active by now"));
    core.switch_profile("work".into()).unwrap();
    ui.click("Retry");
    shows(&mut ui, "what is connected", |ui| ui.has("GitHub"));
}

#[gpui_kit::test]
fn only_the_last_answer_says_what_is_connected(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let (mut ui, model, core) = at_accounts(&place, &host, &[], cx);
    show(&mut ui, SettingsTab::Edit);
    let first = Turn::take(&core);
    show(&mut ui, SettingsTab::Integrations);
    let second = Turn::take(&core);
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    first.end(&mut ui);
    assert!(!ui.has("GitHub"), "this is from before the change");
    second.end(&mut ui);
    assert!(ui.has("GitHub"));
}

#[gpui_kit::test]
fn a_form_is_filled_with_what_is_known(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let repo = place.repo("shop");
    git(&repo, &["remote", "add", "origin", "https://github.com/contoso/shop.git"]);
    let known = |s: &mut Settings| {
        s.jira.site_url = Some("https://jira.example.com".into());
        s.jira.email = Some("ada@example.com".into());
    };
    Settings::load().unwrap().change(known).unwrap();
    host.answers("GET", "/codeberg/user", 200, json!({ "login": "ada\u{202e}" }));
    let (mut ui, model, core) = at_accounts(&place, &host, &[&repo], cx);
    click_card(&mut ui, "jira", "Connect");
    let both = (value(&mut ui, "Site URL"), value(&mut ui, "Account email"));
    assert_eq!(both, ("https://jira.example.com".into(), "ada@example.com".into()));
    ui.press("escape");
    // The owner of a repository elsewhere is no organization there.
    let azure = |ui: &mut Ui| {
        click_card(ui, "azure", "Connect");
        shows(ui, "the form", |ui| ui.has("Connect to Azure DevOps"));
        let organization = value(ui, "Organization");
        ui.press("escape");
        organization
    };
    assert_eq!(azure(&mut ui), "");
    git(&repo, &["remote", "set-url", "origin", "https://dev.azure.com/contoso/web/_git/shop"]);
    assert_eq!(azure(&mut ui), "contoso");
    Settings::load().unwrap().change(|s| s.hosting.azure_organization = Some("last".into())).unwrap();
    // The next change reads it.
    ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(|ui| ui.sync.minutes = 7, cx)));
    becomes(&mut ui, "it is saved", || stored(&core).sync.minutes == 7);
    assert_eq!(azure(&mut ui), "last");

    // What a server says is shown as it is.
    click_card(&mut ui, "codeberg", "Connect");
    ui.write(TOKEN);
    send(&mut ui, "Connect");
    toast(&mut ui, "Connected to Codeberg as ada<U+202E>.");
}

#[gpui_kit::test]
fn a_form_that_is_late_does_not_open_over_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let repo = place.repo("shop");
    git(&repo, &["remote", "add", "origin", "https://dev.azure.com/contoso/web/_git/shop"]);
    let (mut ui, _, _) = at_accounts(&place, &host, &[&repo], cx);
    const FORM: &str = "Connect to Azure DevOps";
    let is_there = is_inside(&mut ui, "azure");
    let button = ui.elements().into_iter().find(|one| one.label() == Some("Connect") && is_there(one));
    let at = button.unwrap().bounds().center();
    // The answer about the organization cannot come between.
    let press = |times: usize, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        for _ in 0..times {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        }
    };
    ui.with(|window, cx| press(2, window, cx));
    shows(&mut ui, "the form", |ui| ui.has(FORM));
    wait(ui.cx, 300);
    ui.press("escape");
    assert!(!ui.is_open(), "there is only one");

    ui.with(|window, cx| {
        press(1, window, cx);
        drop(ConfirmDialog::new("Another").ask(window, cx));
    });
    wait(ui.cx, 500);
    assert!(ui.is_open() && !ui.has(FORM));
}

#[gpui_kit::test]
fn what_is_cut_off_can_be_read(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (mut ui, _, _) = at_ai(&place, cx);
    let address = format!("https://ai.example.com/{}", "deep/".repeat(40));
    ui.click("Add provider");
    // Names are no ids: all of these are some in the page.
    ui.write("Providers");
    fill(&mut ui, "Base URL", &address);
    send(&mut ui, "Save");
    ui.click("Add provider");
    ui.write("add");
    fill(&mut ui, "Base URL", "https://ai.example.com");
    send(&mut ui, "Save");
    shows(&mut ui, "both", |ui| ui.has("Providers") && ui.has("add"));
    let paths: Vec<_> = ui.elements().iter().map(|one| one.path().to_vec()).collect();
    for (at, path) in paths.iter().enumerate() {
        assert!(!paths[..at].contains(path), "{path:?}");
    }
    let card = is_inside(&mut ui, "Providers");
    let card = ui.elements().into_iter().find(|one| one.role() == Some(Role::Group) && card(one)).unwrap();
    let bounds = card.bounds();
    ui.wait(700); // the last press is over
    ui.move_to(gpui_kit::point(bounds.left() + gpui_kit::px(30.), bounds.bottom() - gpui_kit::px(18.)));
    ui.wait(700);
    assert_eq!(ui.tooltips(), [address]);
}

#[gpui_kit::test]
fn what_is_typed_for_a_profile_is_not_stored_in_another(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    host.answers("GET", "/codeberg/user", 200, json!({ "login": "ada" }));
    let (mut ui, model, _) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "codeberg", "Connect");
    ui.write(TOKEN);
    new_profile(&mut ui, &model, "Work");
    click_last(&mut ui, "Connect");
    shows(&mut ui, "why not", |ui| {
        text(ui).contains("Nothing was sent or changed, because another profile is active by now.")
    });
    assert_eq!(ui.find("Access token").role(), Some(Role::PasswordInput), "it is still there");
    let stored = ["default", "work"].map(|id| Vault::new(id).token("codeberg"));
    assert_eq!((stored, host.requests().len()), ([None, None], 0));
}

#[gpui_kit::test]
fn another_server_needs_its_own_token(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (host, other) = (Host::start(), Host::start());
    place.connected_to(&host, "gitlab");
    let (mut ui, model, core) = at_accounts(&place, &host, &[], cx);
    let at_host = format!("Connected · {}", host.address());
    assert_eq!(about(&mut ui, "GitLab"), at_host);
    let revision = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.revision());
    let before = revision(&mut ui);
    // The same again is no change.
    click_card(&mut ui, "gitlab", "Server…");
    assert!(text(&mut ui).contains(&format!("\"{}\"", host.address())));
    ui.press("enter");
    wait(ui.cx, 50);
    assert!(!ui.is_open());

    let ask = |ui: &mut Ui, address: &str| {
        click_card(ui, "gitlab", "Server…");
        ui.press("ctrl-a");
        ui.write(address);
        ui.press("enter");
        shows(ui, "the question", |ui| ui.has("Change the server of GitLab?"));
    };
    ask(&mut ui, other.address());
    ui.press("escape");
    wait(ui.cx, 50);
    assert_eq!((about(&mut ui, "GitLab"), revision(&mut ui)), (at_host.clone(), before));
    // What is no address changes nothing, and deletes nothing.
    ask(&mut ui, "ftp://nowhere");
    ui.press("tab");
    ui.tab_to("Continue");
    ui.press("enter");
    shows(&mut ui, "why not", |ui| errors(ui).len() == 1);
    assert_eq!((about(&mut ui, "GitLab"), token("gitlab").is_some()), (at_host, true));
    ask(&mut ui, other.address());
    ui.press("tab");
    ui.tab_to("Continue");
    ui.press("enter");
    let there = format!("Not connected. · {}", other.address());
    shows(&mut ui, "it is the other one", |ui| about(ui, "GitLab") == there);
    assert_eq!((token("gitlab"), other.requests().len()), (None, 0), "that one never gets the token");
    assert!(!inside(&mut ui, "gitlab", "Sign in with browser"), "it is only for gitlab.com");

    click_card(&mut ui, "gitlab", "Server…");
    ui.press("ctrl-a");
    ui.press("delete");
    ui.press("enter");
    shows(&mut ui, "none", |ui| about(ui, "GitLab") == "Not connected.");
    assert!(core.hosting_servers(active(&core)).unwrap().gitlab.is_none());
    assert!(inside(&mut ui, "gitlab", "Sign in with browser"));
}

/// The `gud` command does, for one. The token was typed for the server that
/// showed.
#[gpui_kit::test]
fn a_server_that_another_program_changed_is_shown_first(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (host, other) = (Host::start(), Host::start());
    place.connected_to(&host, "gitlab");
    let (mut ui, model, _) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "gitlab", "Disconnect");
    ui.press("tab");
    ui.tab_to("Disconnect");
    ui.press("enter");
    shows(&mut ui, "it is not any more", |ui| about(ui, "GitLab").starts_with("Not connected."));
    let asked = host.requests().len();
    let provider = ProviderConfig {
        name: "theirs".into(),
        base_url: "http://localhost:9/v1".into(),
        models: vec!["m".into()],
        default_model: None,
    };
    let there = other.address().to_owned();
    Settings::load()
        .unwrap()
        .change(|s| {
            s.hosting.gitlab_base_url = Some(there);
            s.ai.active = Some(provider.name.clone());
            s.ai.providers.push(provider);
        })
        .unwrap();
    click_card(&mut ui, "gitlab", "Connect");
    ui.write(TOKEN);
    click_last(&mut ui, "Connect");
    shows(&mut ui, "why not", |ui| text(ui).contains("Nothing was sent or changed"));
    assert_eq!(token("gitlab"), None);
    assert_eq!((host.requests().len(), other.requests().len()), (asked, 0));
    ui.press("escape");
    let now = format!("Not connected. · {}", other.address());
    shows(&mut ui, "the other one", |ui| about(ui, "GitLab") == now);
    let ai = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.ai().map(str::to_owned));
    shows(&mut ui, "the AI", |ui| ai(ui).as_deref() == Some("theirs"));
}

#[gpui_kit::test]
fn a_server_that_cannot_be_saved_changes_nothing(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let (host, other) = (Host::start(), Host::start());
    place.connected_to(&host, "gitlab");
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    let change = |ui: &mut Ui, address: &str| {
        click_card(ui, "gitlab", "Server…");
        ui.press("ctrl-a");
        ui.write(address);
        ui.press("enter");
        wait(ui.cx, 50);
    };
    // The same one, written in another way.
    change(&mut ui, &format!("{}/", host.address().replace("http", "HTTP")));
    assert!(!ui.is_open());
    let lock = locked(&place, "config/settings.toml");
    change(&mut ui, other.address());
    agree(&mut ui, "Continue");
    shows(&mut ui, "why not", |ui| errors(ui).len() == 1);
    wait(ui.cx, 100);
    let there = core.hosting_servers(active(&core)).unwrap().gitlab;
    assert_eq!((token("gitlab").as_deref(), there.as_deref()), (Some("the-token"), Some(host.address())));
    assert_eq!(about(&mut ui, "GitLab"), format!("Connected · {}", host.address()));
    drop(lock);
}

#[gpui_kit::test]
fn a_remembered_login_is_forgotten(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let mut settings = Settings::load().unwrap();
    settings
        .change(|s| {
            s.note_remembered("u", "https://git.example.com");
            s.note_remembered("pw", "https://git.example.com");
            s.note_remembered("p", "C:/keys/id_ed25519");
        })
        .unwrap();
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    let kinds = ["Username", "Password", "Passphrase"];
    let said = |ui: &mut Ui| {
        ui.elements().iter().filter_map(|one| one.description().map(str::to_owned)).collect::<Vec<_>>()
    };
    shows(&mut ui, "all three", |ui| kinds.iter().all(|kind| said(ui).iter().any(|said| said == kind)));
    let stuck = Stuck::now();
    ui.click("Forget C:/keys/id_ed25519");
    shows(&mut ui, "why not", |ui| errors(ui).len() == 1);
    drop(stuck);
    ui.click("Forget C:/keys/id_ed25519");
    shows(&mut ui, "it is gone", |ui| !ui.has("Forget C:/keys/id_ed25519"));
    assert_eq!(core.get_settings().unwrap().remembered.len(), 2);
    for _ in 0..2 {
        click_the(&mut ui, "Forget https://git.example.com", |_| true);
        wait(ui.cx, 50);
    }
    shows(&mut ui, "nothing is left", |ui| text(ui).contains("Nothing is remembered."));
    assert!(core.get_settings().unwrap().remembered.is_empty());
}

// ---- signing in with the browser ----

/// GitHub with an app of the profile, and with a code.
fn github(place: &Place) -> Host {
    let host = Host::start();
    let mut settings = Settings::load().unwrap();
    settings.change(|s| s.oauth.github_client_id = Some("the-app".into())).unwrap();
    let _ = place;
    host.answers("POST", "/login/device/code", 200, json!({
        "device_code": "the-device", "user_code": "ABCD-1234", "verification_uri": "https://github.com/login/device",
        "expires_in": 900, "interval": 0,
    }));
    host.answers(
        "POST",
        "/login/oauth/access_token",
        200,
        json!({ "error": "authorization_pending", "interval": 0 }),
    );
    host.answers("GET", "/user", 200, json!({ "login": "ada" }));
    host
}

fn approve(host: &Host) {
    host.answers(
        "POST",
        "/login/oauth/access_token",
        200,
        json!({ "access_token": TOKEN, "token_type": "bearer" }),
    );
}

fn is_signing_in(core: &Core) -> bool {
    !core.busy().is_empty()
}

const BROWSER: &str = "Sign in with browser";
const COPY: &str = "Copy code and open GitHub";

#[gpui_kit::test]
fn sign_in_shows_the_code_and_waits(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    let gate = host.holds("/login/device/code");
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    assert!(text(&mut ui).contains("Contacting GitHub…"));
    assert_eq!(ui.focused(), ["Cancel"]);
    gate.open();
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
    assert!(text(&mut ui).contains("Waiting for your approval…"));
    assert_eq!(ui.focused(), [COPY]);
    ui.press("enter");
    shows(&mut ui, "the page", |ui| ui.opened() == ["https://github.com/login/device"]);
    let copied = ui.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("ABCD-1234"));
    assert!(ui.has("ABCD-1234"), "it stays until it is approved");
    approve(&host);
    toast(&mut ui, "Connected to GitHub as ada.");
    shows(&mut ui, "it is connected", |ui| about(ui, "GitHub") == "Connected");
    assert!(!ui.is_open() && !is_signing_in(&core));
    assert_eq!(token("github").as_deref(), Some(TOKEN));
}

#[gpui_kit::test]
fn a_sign_in_that_fails_can_be_tried_again(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    host.answers("POST", "/login/device/code", 404, json!({ "message": "no such app" }));
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "that it failed", |ui| ui.has("Retry"));
    assert_eq!((ui.focused(), is_signing_in(&core)), (vec!["Retry".into()], false));
    ui.click("App settings on GitHub");
    shows(&mut ui, "the page", |ui| ui.opened() == ["https://github.com/settings/developers"]);
    ui.press("tab");
    ui.tab_to("Change client ID…");
    ui.press("enter");
    assert_eq!((value(&mut ui, "OAuth client ID").as_str(), ui.has("Retry")), ("the-app", false));
    ui.write("another-app");
    ui.press("enter");
    shows(&mut ui, "that it failed", |ui| ui.has("Retry"));
    let asked = host.requests().pop().unwrap().body;
    assert!(asked.contains("another-app"), "{asked}");
    drop(host);
    ui.press("escape");
    assert!(!ui.is_open());
}

#[gpui_kit::test]
fn the_token_of_a_sign_in_stays_out_of_its_error(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    host.answers("GET", "/user", 422, json!({ "message": format!("bad {TOKEN}") }));
    approve(&host);
    let (mut ui, _, _) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "why not", |ui| ui.has("Retry") && text(ui).contains("bad …"));
    assert!(!text(&mut ui).contains(TOKEN));
    assert_eq!(token("github"), None);
}

#[gpui_kit::test]
fn closing_the_window_of_the_sign_in_cancels_it(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
    assert!(is_signing_in(&core));
    ui.press("escape");
    until(ui.cx, "it is cancelled", |_| !is_signing_in(&core));
    approve(&host);
    wait(ui.cx, 200);
    assert_eq!((token("github"), about(&mut ui, "GitHub").as_str()), (None, "Not connected."));

    // Also right after it began.
    let gate = host.holds("/login/device/code");
    click_card(&mut ui, "github", BROWSER);
    ui.press("escape");
    gate.open();
    wait(ui.cx, 200);
    assert_eq!((token("github"), is_signing_in(&core), ui.is_open()), (None, false, false));
}

#[gpui_kit::test]
fn a_sign_in_that_ends_after_a_profile_switch_does_not_count(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    let (mut ui, model, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
    // It is approved, and only the name of the account is not known yet.
    let gate = host.holds("/user");
    approve(&host);
    until(ui.cx, "the name is asked for", |_| host.count("GET", "/user") > 0);
    new_profile(&mut ui, &model, "Work");
    let before = model.read_with(ui.cx, |model, _| model.revision());
    gate.open();
    until(ui.cx, "it is over", |_| !is_signing_in(&core));
    wait(ui.cx, 100);
    assert!(!ui.is_open());
    assert_eq!(Vault::new("work").token("github"), None);
    assert_eq!(model.read_with(ui.cx, |model, _| model.revision()), before);
    assert!(!text(&mut ui).contains("Connected to GitHub"));
    show(&mut ui, SettingsTab::Integrations);
    shows(&mut ui, "what is connected", |ui| ui.has("GitHub"));
    assert_eq!(about(&mut ui, "GitHub"), "Not connected.");
}

/// What is approved from then on would be for a profile that nobody sees.
#[gpui_kit::test]
fn another_profile_closes_the_window_of_the_sign_in(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    let (mut ui, model, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
    new_profile(&mut ui, &model, "Work");
    shows(&mut ui, "it is closed", |ui| !ui.is_open());
    until(ui.cx, "it is cancelled", |_| !is_signing_in(&core));

    // The client id is typed for the profile that asked.
    Settings::load_profile("default").unwrap().change(|s| s.oauth.github_client_id = None).unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    show(&mut ui, SettingsTab::Integrations);
    shows(&mut ui, "what is connected", |ui| ui.has("GitHub"));
    let asked = host.count("POST", "/login/device/code");
    click_card(&mut ui, "github", BROWSER);
    ui.write("typed-for-default");
    let turn = Turn::take(&core);
    ui.press("enter");
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("work", cx)));
    turn.end(&mut ui);
    is_shown(&mut ui, &model, "Work");
    wait(ui.cx, 100);
    assert_eq!((ui.is_open(), is_signing_in(&core)), (false, false));
    assert_eq!(host.count("POST", "/login/device/code"), asked);
    let id = |profile| Settings::load_profile(profile).unwrap().oauth.github_client_id;
    assert_eq!((id("default").as_deref(), id("work")), (Some("typed-for-default"), None));

    // One that is sent afterwards says so, and stays.
    show(&mut ui, SettingsTab::Integrations);
    shows(&mut ui, "what is connected", |ui| ui.has("GitHub"));
    click_card(&mut ui, "github", BROWSER);
    ui.write("typed-for-work");
    ui.with(|_, cx| model.update(cx, |model, cx| model.switch_profile("default", cx)));
    is_shown(&mut ui, &model, "Default");
    ui.press("enter");
    shows(&mut ui, "why not", |ui| text(ui).contains("another profile is active by now"));
    assert_eq!(value(&mut ui, "OAuth client ID"), "typed-for-work");
    assert_eq!((id("default").as_deref(), id("work")), (Some("typed-for-default"), None));
}

/// Four of them are too many for one line in any language.
#[gpui_kit::test]
fn the_buttons_after_a_sign_in_that_failed_stay_in_the_dialog(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    host.answers("POST", "/login/device/code", 404, json!({ "message": "no such app" }));
    let (mut ui, model, _) = at_accounts(&place, &host, &[], cx);
    for (language, browser, retry) in [
        ("en", BROWSER, "Retry"),
        ("es", "Iniciar sesión en el navegador", "Reintentar"),
        ("pt-PT", "Iniciar sessão no browser", "Tentar novamente"),
    ] {
        let change = |ui: &mut UiSettings| ui.locale = Some(language.into());
        ui.with(|_, cx| model.update(cx, |model, cx| model.change_settings(change, cx)));
        ui.resize(900., 600.);
        click_card(&mut ui, "github", browser);
        shows(&mut ui, "that it failed", |ui| ui.has(retry));
        let dialog = ElementId::from("dialog");
        let all = ui.elements();
        let outer = all.iter().find(|one| one.path().last() == Some(&dialog)).unwrap().bounds();
        let buttons =
            all.iter().filter(|one| one.role() == Some(Role::Button) && one.path().contains(&dialog));
        let buttons: Vec<_> = buttons.map(ElementSnapshot::bounds).collect();
        assert_eq!(buttons.len(), 4);
        for one in buttons {
            let is_in = one.left() >= outer.left() && one.right() <= outer.right();
            assert!(is_in && one.bottom() <= outer.bottom(), "{language}: {one:?} of {outer:?}");
        }
        ui.press("escape");
    }
}

#[gpui_kit::test]
fn without_a_client_id_it_is_asked_for(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = github(&place);
    let mut settings = Settings::load().unwrap();
    settings.change(|s| s.oauth.github_client_id = None).unwrap();
    let (mut ui, _, core) = at_accounts(&place, &host, &[], cx);
    click_card(&mut ui, "github", BROWSER);
    assert!(text(&mut ui).contains("Create an OAuth app on GitHub"));
    assert_eq!(ui.find("Continue").disabled(), Some(true));
    ui.click("Create an OAuth app…");
    shows(&mut ui, "the page", |ui| ui.opened() == ["https://github.com/settings/developers"]);
    ui.click("OAuth client ID");
    ui.write(" the-app ");
    ui.press("enter");
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
    assert_eq!(core.oauth_client_ids(active(&core)).unwrap().github.as_deref(), Some("the-app"));
    ui.press("escape");
    // From now on it is known.
    click_card(&mut ui, "github", BROWSER);
    shows(&mut ui, "the code", |ui| ui.has("ABCD-1234"));
}

// ---- cloning from an account ----

fn repo(name: &str, private: bool, description: Option<&str>) -> serde_json::Value {
    let url = format!("https://git.example.com/{name}.git");
    json!({ "full_name": name, "clone_url": url, "private": private, "description": description })
}

const FILTER: &str = "Filter your repositories";
const REPOS: &str = "/api/v3/user/repos";

/// The dialog, looking at this source.
fn cloning<'a>(
    place: &Place,
    host: &Host,
    source: &str,
    cx: &'a mut TestAppContext,
) -> (Ui<'a>, Entity<AppModel>, Core) {
    set_addresses(host.addresses());
    let (mut ui, model) = start(place, &[], cx);
    ui.click("Clone…");
    ui.click(source);
    let core = core(&model, &mut ui);
    (ui, model, core)
}

/// What can be picked, from the top.
fn listed(ui: &mut Ui) -> Vec<String> {
    let of = ElementId::from("account-repos");
    let elements = ui.elements().into_iter().filter(|one| one.path().contains(&of));
    elements
        .filter(|one| one.role() == Some(Role::Button))
        .filter_map(|one| one.label().map(Into::into))
        .collect()
}

#[gpui_kit::test]
fn repositories_of_an_account_are_filtered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    let (from, parent) = (place.repo("shop"), place.path("clones"));
    std::fs::create_dir(&parent).unwrap();
    let mut shop = repo("ada/shop", false, Some("Sells\u{202e} things"));
    shop["clone_url"] = json!(from);
    host.answers(
        "GET",
        REPOS,
        200,
        json!([shop, repo("org/site", false, None), repo("ada/tools", false, None)]),
    );
    let gate = host.holds(REPOS);
    let (mut ui, model, _) = cloning(&place, &host, "GitHub", cx);
    assert!(text(&mut ui).contains("Looking for repositories…"));
    gate.open();
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert_eq!(ui.focused(), [FILTER]);
    assert_eq!(
        listed(&mut ui),
        ["ada/shop Sells<U+202E> things", "ada/tools", "org/site"],
        "by their owners"
    );
    ui.write("ORG/");
    assert_eq!(listed(&mut ui), ["org/site"]);
    ui.press("enter");
    assert!(ui.is_open(), "nothing is picked");
    assert_eq!(value(&mut ui, "Folder name"), "");
    fill(&mut ui, FILTER, "nowhere");
    assert!(listed(&mut ui).is_empty() && text(&mut ui).contains("No repositories match"));

    fill(&mut ui, FILTER, "shop");
    ui.click("ada/shop Sells<U+202E> things");
    assert_eq!(ui.find("ada/shop Sells<U+202E> things").checked(), Some(true));
    assert_eq!(value(&mut ui, "Folder name"), "shop");
    // Asking again keeps what was typed and picked.
    let gate = host.holds(REPOS);
    ui.click("Refresh the list");
    assert_eq!((listed(&mut ui).len(), ui.find("Refresh the list").disabled()), (1, Some(true)));
    gate.open();
    shows(&mut ui, "it is there again", |ui| ui.find("Refresh the list").disabled() != Some(true));
    assert_eq!((value(&mut ui, FILTER).as_str(), host.count("GET", REPOS)), ("shop", 2));
    assert_eq!(ui.find("ada/shop Sells<U+202E> things").checked(), Some(true));
    fill(&mut ui, "Clone into", &parent);
    ui.click(FILTER);
    ui.press("enter");
    until(ui.cx, "it is open", |cx| {
        model.read_with(cx, |model, _| model.tabs().active().is_some_and(|path| path.ends_with("shop")))
    });
    assert!(std::path::Path::new(&parent).join("shop/a.txt").exists());
}

#[gpui_kit::test]
fn private_ones_are_marked(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    host.answers(
        "GET",
        REPOS,
        200,
        json!([repo("ada/one", true, Some("Mine")), repo("ada/two", false, None)]),
    );
    let (mut ui, _, _) = cloning(&place, &host, "GitHub", cx);
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert_eq!(listed(&mut ui), ["ada/one private Mine", "ada/two"]);
}

#[gpui_kit::test]
fn the_list_says_when_there_are_more_than_200(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    let some = |from: usize, to: usize| -> Vec<_> {
        (from..to).map(|at| repo(&format!("ada/number-{at}"), false, None)).collect()
    };
    host.answers("GET", REPOS, 200, json!(some(0, 100)));
    for page in 1..3 {
        let path = format!("{REPOS}?sort=pushed&per_page=100&page={page}");
        host.answers("GET", &path, 200, json!(some(page * 100 - 100, page * 100)));
    }
    let last = format!("{REPOS}?sort=pushed&per_page=100&page=3");
    host.answers("GET", &last, 200, json!(some(200, 250)));
    let (mut ui, _, _) = cloning(&place, &host, "GitHub", cx);
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert!(listed(&mut ui).len() < 40, "only what can be seen is drawn: {:?}", listed(&mut ui).len());
    ui.press("tab");
    ui.press("shift-tab");
    let list = ui
        .elements()
        .into_iter()
        .find(|one| one.path().last() == Some(&ElementId::from("account-repos")))
        .unwrap();
    for _ in 0..40 {
        ui.wheel(list.bounds().center(), -400.);
    }
    assert!(text(&mut ui).contains("50 more. Type to narrow the list."));
    fill(&mut ui, FILTER, "number-249");
    assert_eq!(listed(&mut ui), ["ada/number-249"]);
}

#[gpui_kit::test]
fn the_last_source_is_remembered(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    let (mut ui, model, _) = cloning(&place, &host, "GitLab", cx);
    shows(&mut ui, "that there is no account", |ui| ui.has("Connect to GitLab"));
    assert!(text(&mut ui).contains("Connect your account to pick from your GitLab repositories here."));
    ui.press("escape");
    ui.click("Clone…");
    assert_eq!(ui.find("GitLab").selected(), Some(true));
    shows(&mut ui, "that there is no account", |ui| ui.has("Connect to GitLab"));
    ui.click("Connect to GitLab");
    assert!(!ui.is_open());
    let page = model.read_with(ui.cx, |model, _| model.page());
    assert_eq!(page, Page::Settings(SettingsTab::Integrations));
    ui.press("escape");
    ui.click("Clone…");
    ui.click("URL");
    assert_eq!(ui.focused(), ["Repository URL"]);
    ui.press("escape");
    ui.click("Clone…");
    assert_eq!(ui.focused(), ["Repository URL"]);
}

#[gpui_kit::test]
fn an_old_azure_token_asks_for_the_organization(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "azure-devops");
    let there = json!({ "value": [{ "id": "1", "name": "shop", "remoteUrl": "https://dev.azure.com/contoso/web/_git/shop",
        "project": { "id": "2", "name": "web", "visibility": "private" } }] });
    host.answers("GET", "/azure/contoso/_apis/git/repositories", 200, there);
    host.answers(
        "GET",
        "/azure/contoso/_apis/connectionData",
        200,
        json!({ "user": { "displayName": "ada" } }),
    );
    host.answers("GET", "/azure/other/_apis/connectionData", 401, json!({}));
    let (mut ui, _, core) = cloning(&place, &host, "Azure DevOps", cx);
    shows(&mut ui, "the question", |ui| ui.has("Organization"));
    assert_eq!(
        (ui.focused(), ui.find("Show repositories").disabled()),
        (vec!["Organization".into()], Some(true))
    );
    ui.write("other");
    ui.press("enter");
    shows(&mut ui, "that it is another one", |ui| {
        text(ui).contains("did not accept this token for the organization")
    });
    assert_eq!(value(&mut ui, "Organization"), "other");
    fill(&mut ui, "Organization", " https://dev.azure.com/contoso ");
    ui.press("enter");
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert_eq!((ui.focused(), listed(&mut ui)), (vec![FILTER.into()], vec!["web/shop private".into()]));
    assert_eq!(core.azure_organization(active(&core)).unwrap().as_deref(), Some("contoso"));
}

#[gpui_kit::test]
fn the_button_of_a_host_opens_its_repositories(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "codeberg");
    host.answers("GET", "/codeberg/user/repos", 200, json!([repo("ada/one", false, None)]));
    let (mut ui, _, _) = at_accounts(&place, &host, &[], cx);
    assert!(!inside(&mut ui, "github", "Clone…"));
    click_card(&mut ui, "codeberg", "Clone…");
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert_eq!(listed(&mut ui), ["ada/one"]);
}

#[gpui_kit::test]
fn an_answer_for_the_last_source_does_not_count(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "codeberg");
    place.connected_to(&host, "github");
    host.answers("GET", "/codeberg/user/repos", 200, json!([repo("ada/late", false, None)]));
    host.answers("GET", REPOS, 500, json!({ "message": "not today" }));
    let gate = host.holds("/codeberg/user/repos");
    let (mut ui, _, _) = cloning(&place, &host, "Codeberg", cx);
    until(ui.cx, "it is asked", |_| host.count("GET", "/codeberg/user/repos") == 1);
    ui.click("GitHub");
    shows(&mut ui, "that it failed", |ui| ui.has("Retry"));
    gate.open();
    wait(ui.cx, 200);
    assert!(ui.has("Retry") && text(&mut ui).contains("not today"));
    host.answers("GET", REPOS, 200, json!([repo("ada/one", false, None)]));
    // Whoever is somewhere else by then stays there.
    ui.click("Retry");
    ui.click("Clone into");
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    assert_eq!((ui.focused(), listed(&mut ui)), (vec!["Clone into".into()], vec!["ada/one".into()]));
}

/// The first of two answers for the same source, when it comes last.
#[gpui_kit::test]
fn a_list_from_before_the_accounts_changed_does_not_count(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    host.answers("GET", REPOS, 200, json!([repo("ada/old", false, None)]));
    let gate = host.holds(REPOS);
    let (mut ui, model, core) = cloning(&place, &host, "GitHub", cx);
    until(ui.cx, "it is asked", |_| host.count("GET", REPOS) == 1);
    // By now nobody is connected any more.
    core.github_disconnect(active(&core)).unwrap();
    ui.with(|_, cx| model.update(cx, |model, cx| model.accounts_changed(cx)));
    shows(&mut ui, "that there is no account", |ui| ui.has("Connect to GitHub"));
    gate.open();
    wait(ui.cx, 300);
    assert!(ui.has("Connect to GitHub") && !ui.has(FILTER));
}

#[gpui_kit::test]
fn what_was_picked_is_in_the_list(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    let gone = repo("ada/one", false, None);
    let stays = repo("bob/two", false, None);
    host.answers("GET", REPOS, 200, json!([gone, stays]));
    let (mut ui, _, _) = cloning(&place, &host, "GitHub", cx);
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    let is_ready = |ui: &mut Ui| {
        let start = ui
            .elements()
            .into_iter()
            .find(|one| one.label() == Some("Clone") && one.path().last() == Some(&ElementId::from("start")));
        start.unwrap().disabled() != Some(true)
    };
    let refresh = |ui: &mut Ui, count| {
        ui.click("Refresh the list");
        until(ui.cx, "it is asked", |_| host.count("GET", REPOS) == count);
        shows(ui, "it is there again", |ui| ui.find("Refresh the list").disabled() != Some(true));
    };
    ui.click("bob/two");
    host.answers("GET", REPOS, 200, json!([stays]));
    refresh(&mut ui, 2);
    assert_eq!((value(&mut ui, "Folder name").as_str(), is_ready(&mut ui)), ("two", true));
    host.answers("GET", REPOS, 200, json!([gone]));
    refresh(&mut ui, 3);
    assert_eq!((value(&mut ui, "Folder name").as_str(), is_ready(&mut ui)), ("", false));

    // Nor does it go along to another source.
    ui.click("ada/one");
    assert!(is_ready(&mut ui));
    ui.click("URL");
    assert_eq!((value(&mut ui, "Repository URL").as_str(), value(&mut ui, "Folder name").as_str()), ("", ""));
}

#[gpui_kit::test]
fn a_clone_that_runs_is_left_alone_and_can_be_cancelled(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "github");
    let parent = place.path("clones");
    std::fs::create_dir(&parent).unwrap();
    // Git is held at its first question to the server.
    std::env::set_var("GIT_ALLOW_PROTOCOL", "file:http");
    let mut large = repo("ada/large", false, None);
    large["clone_url"] = json!(host.url("/git/large.git"));
    host.answers("GET", REPOS, 200, json!([large, repo("ada/other", false, None)]));
    let asked = "/git/large.git/info/refs";
    let gate = host.holds(asked);
    let (mut ui, model, core) = cloning(&place, &host, "GitHub", cx);
    shows(&mut ui, "they are there", |ui| ui.has(FILTER));
    fill(&mut ui, "Clone into", &parent);
    ui.click("ada/large");
    ui.click(FILTER);
    ui.press("enter");
    until(ui.cx, "Git asks for it", |_| host.count("GET", asked) == 1);

    ui.click("ada/other");
    ui.click("GitLab");
    assert_eq!(ui.find("ada/large").checked(), Some(true), "it is the one that is cloned");
    assert_eq!((value(&mut ui, "Folder name").as_str(), ui.find("GitHub").selected()), ("large", Some(true)));
    let progress =
        |id: &str, line: &str| Event::CloneProgress { id: id.into(), line: line.into(), percent: Some(5) };
    // Nothing says which number it has here.
    for number in 0..200 {
        let of = format!("clone-{number}");
        model.update(ui.cx, |_, cx| cx.emit(progress(&of, "Receiving\u{202e}")));
    }
    ui.with(|_, _| ());
    assert!(text(&mut ui).contains("Receiving<U+202E>"));
    model.update(ui.cx, |_, cx| cx.emit(progress("clone-of-another", "Not this one")));
    ui.with(|_, _| ());
    assert!(text(&mut ui).contains("Receiving") && !text(&mut ui).contains("Not this one"));

    let cancel = |one: &ElementSnapshot| one.path().last() == Some(&ElementId::from("cancel"));
    click_the(&mut ui, "Cancel", cancel);
    until(ui.cx, "it is over", |_| core.busy().is_empty());
    shows(&mut ui, "it can be tried again", |ui| ui.find("ada/other").disabled() != Some(true));
    assert_eq!(value(&mut ui, "Folder name"), "large", "what was picked is still there");
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
    drop(gate);
    std::env::set_var("GIT_ALLOW_PROTOCOL", "file");
}

#[gpui_kit::test]
fn an_organization_is_sent_once(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = Host::start();
    place.connected_to(&host, "azure-devops");
    let path = "/azure/contoso/_apis/connectionData";
    host.answers("GET", path, 200, json!({ "user": { "displayName": "ada" } }));
    let gate = host.holds(path);
    let (mut ui, _, _) = cloning(&place, &host, "Azure DevOps", cx);
    shows(&mut ui, "the question", |ui| ui.has("Organization"));
    ui.write("contoso");
    ui.press("enter");
    ui.press("enter");
    wait(ui.cx, 200);
    assert_eq!(host.count("GET", path), 1);
    drop(gate);
}
