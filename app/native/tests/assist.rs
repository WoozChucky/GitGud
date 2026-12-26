//! What the AI is asked for: only when somebody presses a button, once, and
//! nothing that was typed is lost by it. The provider is a server of the test.

mod common;

use std::io::Read as _;
use std::net::TcpListener;
use std::sync::mpsc;

use common::host::Host;
use common::place::{commit, git, until, wait, write, Place};
use common::whole::{is_read, shows, start};
use common::Ui;
use gitgud_native::app::{self, AppModel, Page, RepoState};
use gitgud_native::assist;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Entity, Role, TestAppContext};
use gpui_platform_windows::WindowsPlatform;
use gud_store::ai::ProviderConfig;
use gud_store::ProfileDraft;
use gud_ui_core::history::SettingsTab;
use serde_json::{json, Value};

const ASKED: &str = "/ai/chat/completions";
const SUMMARY: &str = "Commit summary";
const DESCRIPTION: &str = "Description (optional)";
const WRITE: &str = "Write with AI";

/// The profile has this provider. Before the window opens.
fn provider(url: String) {
    let mut settings = gud_store::Settings::load().unwrap();
    let provider = ProviderConfig {
        name: "Test AI".into(),
        base_url: url,
        models: vec!["m".into()],
        default_model: None,
    };
    settings
        .change(|settings| {
            settings.ai.providers = vec![provider];
            settings.ai.active = Some("Test AI".into());
        })
        .unwrap();
}

fn says(host: &Host, text: &str) {
    host.answers(
        "POST",
        ASKED,
        200,
        json!({ "choices": [{ "message": { "role": "assistant", "content": text } }] }),
    );
}

fn host_with(text: &str) -> Host {
    let host = Host::start();
    provider(host.url("/ai"));
    says(&host, text);
    host
}

/// What the provider was told, all in one.
fn told(host: &Host, at: usize) -> String {
    let messages = &host.requests()[at].json()["messages"];
    let texts = messages.as_array().unwrap().iter().filter_map(|message| message["content"].as_str());
    texts.collect::<Vec<_>>().join("\n")
}

fn asked(host: &Host) -> usize {
    host.count("POST", ASKED)
}

fn active(ui: &mut Ui, model: &Entity<AppModel>) -> Entity<RepoState> {
    model.read_with(ui.cx, |model, _| model.active().cloned().unwrap())
}

fn text(ui: &mut Ui, field: &str) -> String {
    let fields = ui.elements().into_iter().filter(|element| {
        element.label() == Some(field)
            && matches!(element.role(), Some(Role::TextInput | Role::MultilineTextInput))
    });
    fields.filter_map(|field| field.value().map(str::to_owned)).next().unwrap_or_default()
}

fn draft(ui: &mut Ui, path: &str) -> String {
    ui.with(|_, cx| app::drafts(cx).read(cx).get(path).message())
}

/// Until the files that changed are listed.
fn sees_changes(ui: &mut Ui, model: &Entity<AppModel>) {
    let repo = active(ui, model);
    until(ui.cx, "the files are listed", |cx| {
        repo.read_with(cx, |repo, _| {
            repo.data().status.as_ref().is_some_and(|status| !status.entries.is_empty())
        })
    });
    ui.with(|_, _| ());
}

fn explain(ui: &mut Ui, model: &Entity<AppModel>, subject: &str) {
    let repo = active(ui, model);
    ui.with(|window, cx| {
        assist::explain(&repo, "commit:HEAD".into(), subject.into(), window, cx);
    });
    ui.wait(0);
}

fn dialogs(ui: &mut Ui) -> usize {
    ui.with(|window, _| window.find_all_by_role(Role::Dialog).len())
}

fn tree(ui: &mut Ui) -> String {
    ui.with(|window, _| window.debug_a11y_tree_json()).unwrap()
}

#[gpui_kit::test]
fn one_explanation_at_a_time(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("Because of **the first**.");
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    wait(ui.cx, 100);
    assert_eq!(asked(&host), 0, "nobody has asked for anything");
    let gate = host.holds(ASKED);
    explain(&mut ui, &model, "One");
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    assert!(ui.has("thinking…"));
    explain(&mut ui, &model, "Two");
    until(ui.cx, "and again", |_| asked(&host) == 2);
    assert_eq!(dialogs(&mut ui), 1);
    gate.open();
    shows(&mut ui, "the answer", |ui| tree(ui).contains("the first"));
    assert!(tree(&mut ui).contains("Two") && !ui.has("thinking…"));
    ui.press("escape");
    assert_eq!(dialogs(&mut ui), 0);

    host.answers("POST", ASKED, 500, json!({ "error": { "message": "out of order" } }));
    explain(&mut ui, &model, "Three");
    shows(&mut ui, "what is wrong", |ui| tree(ui).contains("out of order"));
    assert!(!ui.has("Copy"), "there is nothing to copy");
}

/// A provider that never answers. Tells when a request came, and when the other
/// side has gone. It never hangs up itself: that would look the same.
fn silent_provider() -> mpsc::Receiver<&'static str> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    provider(format!("http://{}/ai", listener.local_addr().unwrap()));
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok((mut connection, _)) = listener.accept() {
            let tell = tell.clone();
            std::thread::spawn(move || {
                let mut some = [0; 4096];
                let mut is_first = true;
                loop {
                    match connection.read(&mut some) {
                        Ok(1..) if is_first => {
                            is_first = false;
                            let _ = tell.send("asked");
                        }
                        Ok(1..) => {}
                        _ => break,
                    }
                }
                let _ = tell.send("gone");
            });
        }
    });
    told
}

#[gpui_kit::test]
fn closing_it_ends_the_request(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let provider = silent_provider();
    let path = place.repo("shop");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    explain(&mut ui, &model, "One");
    until(ui.cx, "it is asked", |_| provider.try_recv() == Ok("asked"));
    ui.press("escape");
    until(ui.cx, "nobody waits", |_| provider.try_recv() == Ok("gone"));

    // The same for a message that is stopped.
    sees_changes(&mut ui, &model);
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| provider.try_recv() == Ok("asked"));
    ui.click("Stop writing");
    until(ui.cx, "nobody waits", |_| provider.try_recv() == Ok("gone"));
    assert!(ui.has(WRITE) && draft(&mut ui, &path).is_empty());
}

/// The dialog is open long before, with the keyboard on its button.
#[gpui_kit::test]
fn an_explanation_is_said_and_scrolls_by_keyboard(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let text = format!("It was **slow**.\n\n- one\n\n{}", "More of it.\n\n".repeat(400));
    let _host = host_with(&text);
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    explain(&mut ui, &model, "One");
    shows(&mut ui, "the answer", |ui| ui.has("Copy"));
    let said = |ui: &mut Ui| {
        let said = ui.elements().into_iter().filter(|one| one.role() == Some(Role::Status));
        said.filter_map(|one| one.label().map(str::to_owned)).collect::<Vec<_>>()
    };
    shows(&mut ui, "it is said", |ui| {
        said(ui).iter().any(|text| text.starts_with("It was slow.\none\nMore of it."))
    });
    assert!(said(&mut ui).iter().all(|text| text.chars().count() <= 2001), "but not for minutes");

    assert_eq!(ui.focused(), ["Close"]);
    let is_at = |ui: &mut Ui| {
        let answer = ui.with(|window, _| window.find("answer").bounds().top());
        let first = ui.elements().into_iter().find(|one| one.label() == Some("It was slow."));
        first.map(|first| f32::from(answer - first.bounds().top()))
    };
    let start = is_at(&mut ui).unwrap();
    for key in ["pagedown", "end"] {
        ui.press(key);
        assert_eq!(is_at(&mut ui), None, "{key}: the first line is out of view");
    }
    ui.press("home");
    assert_eq!(is_at(&mut ui), Some(start));
    // Space presses the button, and scrolls the text when that has the keyboard.
    ui.press("shift-tab");
    ui.press("shift-tab");
    ui.press("space");
    assert!(dialogs(&mut ui) == 1 && is_at(&mut ui).is_none());
}

#[gpui_kit::test]
fn an_explanation_can_be_copied(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let _host = host_with("It was **slow**.\n\n- one\n- two");
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], cx);
    explain(&mut ui, &model, "One");
    shows(&mut ui, "the answer", |ui| ui.has("Copy"));
    ui.click("Copy");
    let copied = ui.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("It was **slow**.\n\n- one\n- two"));
}

#[gpui_kit::test]
fn without_a_provider_the_settings_open(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let path = place.repo("shop");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    let page = |ui: &mut Ui| model.read_with(ui.cx, |model, _| model.page());
    ui.click("Set up AI messages");
    assert_eq!(page(&mut ui), Page::Settings(SettingsTab::Ai));
    ui.with(|_, cx| model.update(cx, |model, cx| model.show_page(Page::Repositories, cx)));
    explain(&mut ui, &model, "One");
    assert_eq!(page(&mut ui), Page::Settings(SettingsTab::Ai));
    assert_eq!(dialogs(&mut ui), 0);
}

#[gpui_kit::test]
fn a_message_is_written_for_what_will_be_committed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("Add it\n\nIt was missing.");
    let path = place.repo("shop");
    commit(&path, "a.txt", "of the last commit\n", "Last one");
    write(&path, "staged.txt", "in the index\n");
    write(&path, "a.txt", "not in the index\n");
    git(&path, &["add", "staged.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("for #12");
    ui.click(WRITE);
    shows(&mut ui, "the message", |ui| text(ui, SUMMARY) == "Add it");
    assert_eq!(text(&mut ui, DESCRIPTION), "It was missing.");
    let first = told(&host, 0);
    assert!(first.contains("in the index") && first.contains("for #12"), "{first}");
    assert!(!first.contains("not in the index"), "that is not staged: {first}");
    // What was typed comes back.
    ui.click("Undo");
    assert_eq!((text(&mut ui, SUMMARY), text(&mut ui, DESCRIPTION)), ("for #12".into(), String::new()));

    // With nothing staged the button commits all.
    git(&path, &["reset", "-q"]);
    let repo = active(&mut ui, &model);
    ui.with(|_, cx| repo.update(cx, |repo, cx| drop(repo.refresh(gud_ui_core::repo::Scope::All, cx))));
    shows(&mut ui, "nothing is staged", |ui| tree(ui).contains("\"Staged (0)\""));
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 2);
    assert!(told(&host, 1).contains("not in the index"));
    shows(&mut ui, "it is there", |ui| ui.has(WRITE));

    ui.click("Amend last commit");
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 3);
    assert!(told(&host, 2).contains("of the last commit"));
}

#[gpui_kit::test]
fn typing_while_it_is_written_is_not_replaced(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("Written by it");
    let path = place.repo("shop");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    let gate = host.holds(ASKED);
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    ui.click(SUMMARY);
    ui.write("Mine");
    gate.open();
    shows(&mut ui, "it is offered", |ui| ui.has("Use the AI's text"));
    assert_eq!(text(&mut ui, SUMMARY), "Mine");
    ui.click("Use the AI's text");
    assert_eq!(text(&mut ui, SUMMARY), "Written by it");
    assert!(!ui.has("Use the AI's text"));
    ui.click("Undo");
    assert_eq!(text(&mut ui, SUMMARY), "Mine");

    // An error leaves it alone too.
    host.answers("POST", ASKED, 500, Value::Null);
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 2);
    shows(&mut ui, "it is over", |ui| ui.has(WRITE));
    assert_eq!(text(&mut ui, SUMMARY), "Mine");
}

/// A code block with nothing in it is no message.
#[gpui_kit::test]
fn an_empty_message_replaces_nothing(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("```\n```");
    let path = place.repo("shop");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Mine");
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    shows(&mut ui, "it is over", |ui| ui.has(WRITE));
    assert_eq!(text(&mut ui, SUMMARY), "Mine");
    assert!(!ui.has("Undo") && !ui.has("Use the AI's text"));
}

#[gpui_kit::test]
fn a_message_arrives_in_its_repository_also_from_another_tab(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("For the first");
    let (first, second) = (place.repo("first"), place.repo("second"));
    write(&first, "new.txt", "new\n");
    write(&second, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&second, &first], cx);
    sees_changes(&mut ui, &model);
    let gate = host.holds(ASKED);
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    ui.with(|_, cx| model.update(cx, |model, cx| model.open(&second, cx)));
    is_read(&mut ui, &model);
    ui.click(SUMMARY);
    ui.write("Of the second");
    // Not even the tab has to be there.
    ui.with(|_, cx| model.update(cx, |model, cx| model.close(&first, cx)));
    gate.open();
    until(ui.cx, "it is in the draft", |cx| {
        cx.update(|cx| app::drafts(cx).read(cx).get(&first).message()) == "For the first"
    });
    assert_eq!(text(&mut ui, SUMMARY), "Of the second");
}

#[gpui_kit::test]
fn another_wording_opens_the_amend_form(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("Say why\n\nBetter.");
    let path = place.repo("shop");
    let oid = commit(&path, "a.txt", "a\n", "wip");
    // What is staged stays out of it.
    write(&path, "staged.txt", "in the index\n");
    git(&path, &["add", "staged.txt"]);
    let (mut ui, model) = start(&place, &[&path], cx);
    let repo = active(&mut ui, &model);
    ui.with(|window, cx| assist::recompose(&repo, oid, window, cx));
    shows(&mut ui, "the form", |ui| ui.has("Amend"));
    assert!(told(&host, 0).contains("wip"));
    assert_eq!(dialogs(&mut ui), 1);
    assert_eq!(text(&mut ui, "Message"), "Say why\n\nBetter.");
    assert_eq!(git(&path, &["log", "-1", "--format=%s"]).trim(), "wip", "nothing before the button");
    ui.click("Amend");
    until(ui.cx, "it is amended", |_| git(&path, &["log", "-1", "--format=%s"]).trim() == "Say why");
    assert_eq!(git(&path, &["diff", "--cached", "--name-only"]).trim(), "staged.txt");
}

/// Git calls a program for a file it stages, which waits as long as there is a
/// file `hold`.
fn slow_staging(path: &str) {
    write(path, ".git/slow.sh", "while [ -e .git/hold ]; do sleep 0.05; done\ncat\n");
    write(path, ".git/info/attributes", "*.slow filter=slow\n");
    git(path, &["config", "filter.slow.clean", "sh .git/slow.sh"]);
}

/// The message is about what a commit would take, also of files that are on
/// their way into the index.
#[gpui_kit::test]
fn a_message_waits_for_the_files_that_are_staged(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("About it");
    let path = place.repo("shop");
    slow_staging(&path);
    write(&path, "new.slow", "staged meanwhile\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    write(&path, ".git/hold", "");
    // Nothing is staged when it is pressed, so it would be about all files.
    ui.click("Stage all");
    ui.click(WRITE);
    wait(ui.cx, 300);
    assert_eq!(asked(&host), 0);
    write(&path, "later.txt", "not staged\n");
    std::fs::remove_file(format!("{path}/.git/hold")).unwrap();
    until(ui.cx, "it is asked", |_| asked(&host) == 1);
    let told = told(&host, 0);
    assert!(told.contains("staged meanwhile") && !told.contains("later.txt"), "{told}");
    shows(&mut ui, "the message", |ui| text(ui, SUMMARY) == "About it");
}

/// The provider of the other profile gets nothing of this one. The core refuses
/// it too, so this stays green without the check in `assist/write.rs`, which only
/// saves the question.
#[gpui_kit::test]
fn nothing_is_sent_after_the_profile_changed(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let host = host_with("For nobody");
    let path = place.repo("shop");
    slow_staging(&path);
    write(&path, "one.slow", "of the first\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    write(&path, ".git/hold", "");
    ui.click("Stage all");
    ui.click(WRITE);
    let first = model.read_with(ui.cx, |model, _| model.profile_id());
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    wait(ui.cx, 300);
    std::fs::remove_file(format!("{path}/.git/hold")).unwrap();
    until(ui.cx, "the other profile", |cx| {
        model.read_with(cx, |model, _| !model.is_switching() && model.profile_id() != first)
    });
    until(ui.cx, "it is staged", |_| !git(&path, &["diff", "--cached", "--name-only"]).is_empty());
    // As long as it takes to read what has changed.
    wait(ui.cx, 1000);
    assert_eq!(asked(&host), 0);
}

/// The next profile may have another provider, or none.
#[gpui_kit::test]
fn another_profile_ends_what_was_asked(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    let provider = silent_provider();
    let path = place.repo("shop");
    write(&path, "new.txt", "new\n");
    let (mut ui, model) = start(&place, &[&path], cx);
    sees_changes(&mut ui, &model);
    ui.click(WRITE);
    until(ui.cx, "it is asked", |_| provider.try_recv() == Ok("asked"));
    explain(&mut ui, &model, "One");
    until(ui.cx, "it is asked", |_| provider.try_recv() == Ok("asked"));
    let work = ProfileDraft { name: "Work".into(), ..ProfileDraft::default() };
    model.update(ui.cx, |model, cx| model.create_profile(work, cx).detach());
    let mut gone = 0;
    until(ui.cx, "nobody waits", |_| {
        gone += usize::from(provider.try_recv() == Ok("gone"));
        gone == 2
    });
    ui.wait(0);
    assert_eq!(dialogs(&mut ui), 0);
}

/// `cargo test --release -p gitgud-native --test assist -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "only prints how long it takes"]
fn how_long_a_very_long_answer_takes(cx: &mut TestAppContext) {
    let place = Place::new(cx);
    // As on the screen. In other tests every letter is as wide, at no cost.
    let system = WindowsPlatform::new(true).unwrap();
    let system = gpui::Platform::text_system(&system);
    let mut cx = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, system);
    cx.executor().allow_parking();
    cx.update(|cx| {
        gitgud_native::ui::init(cx);
        gitgud_native::texts::init(Some("en"), cx);
    });
    let host = host_with("");
    let path = place.repo("shop");
    let (mut ui, model) = start(&place, &[&path], &mut cx);
    for (kind, piece) in [("words", "some words of it "), ("no space", "abcdefghijklmnop")] {
        for kilobytes in [16, 32, 64, 200] {
            let text = piece.repeat(kilobytes * 1024 / piece.len());
            says(&host, &text);
            assert_eq!(dialogs(&mut ui), 0);
            explain(&mut ui, &model, "One");
            let mut longest = std::time::Duration::ZERO;
            while !ui.has("Copy") {
                std::thread::sleep(std::time::Duration::from_millis(5));
                let begin = std::time::Instant::now();
                ui.wait(0);
                longest = longest.max(begin.elapsed());
            }
            let mut takes = Vec::new();
            for key in ["down", "down", "end", "up", "up"] {
                let begin = std::time::Instant::now();
                ui.press(key);
                takes.push(begin.elapsed().as_millis());
            }
            eprintln!("{kilobytes} KB in one line, {kind}: {longest:?} at first, {takes:?} ms after a key");
            ui.press("escape");
        }
    }
}
