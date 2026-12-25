//! Prompts nobody can answer any more, with the real helper: it is gone, or
//! git is gone and it alone still waits.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gud_app::lifecycle::interface::Interface;
use gud_app::{Core, CoreOptions, Event, EventSink};
use tempfile::TempDir;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(30);
const HELPER: &str = env!("CARGO_BIN_EXE_gud-askpass");

struct Sink(UnboundedSender<Event>);

impl EventSink for Sink {
    fn send(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

async fn start(folder: &Path) -> (Core, UnboundedReceiver<Event>) {
    gud_store::credentials::use_memory();
    std::env::set_var("GUD_CONFIG_DIR", folder.join("config"));
    let helpers = folder.join("helpers");
    std::fs::create_dir(&helpers).unwrap();
    std::fs::copy(HELPER, helpers.join(Path::new(HELPER).file_name().unwrap())).unwrap();
    let (sender, events) = unbounded_channel();
    let options = CoreOptions {
        events: Arc::new(Sink(sender)),
        runtime: tokio::runtime::Handle::current(),
        helpers,
        version: "1.2.3",
        interface: Interface::Native,
        opened: Vec::new(),
    };
    let core = Core::new(options);
    core.start(core.handler()).await.unwrap();
    (core, events)
}

/// The session id of the prompt that comes, and of the one that goes.
async fn asked(events: &mut UnboundedReceiver<Event>) -> String {
    match timeout(LIMIT, events.recv()).await.expect("nothing was asked") {
        Some(Event::Prompt(prompt)) => prompt.session_id,
        other => panic!("{other:?} instead of a prompt"),
    }
}

async fn gone(events: &mut UnboundedReceiver<Event>) -> String {
    let event = timeout(LIMIT, events.recv()).await.expect("nobody said that the prompt is gone").unwrap();
    assert_eq!(event.name(), "gud://prompt-gone");
    event.payload()["session_id"].as_str().unwrap().to_string()
}

fn git(repo: &Path, args: &[&str]) {
    assert!(std::process::Command::new("git").args(args).current_dir(repo).status().unwrap().success());
}

fn repository_with_hook(folder: &Path, hook: &str) -> PathBuf {
    let (repo, hooks) = (folder.join("repo"), folder.join("hooks"));
    std::fs::create_dir(&repo).unwrap();
    std::fs::create_dir(&hooks).unwrap();
    std::fs::write(hooks.join("post-commit"), hook).unwrap();
    git(&repo, &["init", "-q"]);
    let hooks = hooks.display().to_string();
    for (key, value) in [("user.name", "T"), ("user.email", "t@test.invalid"), ("commit.gpgsign", "false")] {
        git(&repo, &["config", key, value]);
    }
    git(&repo, &["config", "core.hooksPath", &hooks]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    git(&repo, &["add", "-A"]);
    repo
}

/// One test for both, because they share the environment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_is_gone_with_the_helper_or_with_git() {
    let folder = TempDir::new().unwrap();
    let (core, mut events) = start(folder.path()).await;

    let mut helper = tokio::process::Command::new(HELPER)
        .arg("Password for 'https://ann@git.invalid':")
        .env("GUD_SOCKET_PORT", gud_ipc::portfile::read().unwrap().to_string())
        .env("GUD_ASKPASS_SESSION_ID", "one")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert_eq!(asked(&mut events).await, "one");
    helper.kill().await.unwrap();
    assert_eq!(gone(&mut events).await, "one");
    assert!(core.prompt_pending().await.unwrap().is_empty());
    assert!(core.prompt_answer("one".into(), "x".into(), None).await.is_err());

    // The hook leaves a helper behind, which git does not wait for.
    let hook = "#!/bin/sh\n\"$GIT_ASKPASS\" \"Password for 'https://ann@git.invalid':\" > ../answer 2>&1 &\n\
        for i in $(seq 100); do [ -s ../asked ] && break; sleep 0.1; done\n";
    let repo = repository_with_hook(folder.path(), hook);
    let commit = core.commit(repo.display().to_string(), "c1".into(), None, None, None, None);
    let prompts = async {
        let session = asked(&mut events).await;
        std::fs::write(folder.path().join("asked"), "yes").unwrap();
        assert_eq!(gone(&mut events).await, session);
    };
    let (commit, ()) = timeout(LIMIT, async { tokio::join!(commit, prompts) }).await.expect("git hangs");
    commit.unwrap();
    let answer = || std::fs::read_to_string(folder.path().join("answer")).unwrap_or_default();
    timeout(LIMIT, async {
        while !answer().contains("not answered in time") || !core.busy().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the helper still waits");
    core.shutdown();
}
