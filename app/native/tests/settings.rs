//! The settings, the profiles, the accounts and signing in, in the whole window
//! with a real core.

mod common;

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt as _;

use common::host::Host;
use common::place::{git, until, wait, Place};
use common::whole::{shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, Page};
use gpui_kit::test::ElementSnapshot;
use gpui_kit::{ElementId, Entity, Role, SharedString, TestAppContext};
use gud_app::addresses::set_addresses;
use gud_app::{Core, ProfileId};
use gud_store::{ProfileDraft, Settings, UiSettings, Vault};
use gud_ui_core::history::SettingsTab;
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
            model.change_settings(|ui| ui.sync.minutes = 60, cx);
            model.switch_profile("work", cx);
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
    let vault = Vault::new("work");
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

/// Whether a card has this button.
fn inside(ui: &mut Ui, card: &str, button: &str) -> bool {
    let card = ElementId::from(SharedString::from(card.to_owned()));
    ui.elements().iter().any(|one| one.label() == Some(button) && one.path().contains(&card))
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
    let card = ElementId::from(SharedString::from(card.to_owned()));
    click_the(ui, button, |one| one.path().contains(&card));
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
    fill(&mut ui, "Base URL", "http://localhost:9/v1");
    send(&mut ui, "Save");
    assert_eq!(
        (stored().as_deref(), ai(&core).providers[0].base_url.as_str()),
        (Some(KEY), "http://localhost:9/v1")
    );
    click_card(&mut ui, "openai", "Edit");
    ui.click("API key");
    ui.write("another");
    send(&mut ui, "Save");
    assert_eq!(stored().as_deref(), Some("another"));
    for file in std::fs::read_dir(place.path("config")).unwrap().flatten() {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        assert!(!text.contains(KEY) && !text.contains("another"), "{:?}", file.path());
    }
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
