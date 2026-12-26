//! The AI is asked about the conflicts of a file. The provider is a server of
//! the test.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use common::{core, git, init_repo, text};
use gud_app::account::{OTHER_CONFLICT, OTHER_PROFILE};
use gud_app::ai::{Answer, OpenConflict};
use gud_app::{Core, ProfileId};
use gud_git::ops::{MergeText, Stages};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, MutexGuard};

const KEY: &str = "made-up-key-of-a-test-0123456789";

/// Answers every request with the same words, after `before` was done.
struct Provider {
    url: String,
    /// The words that came, each request as a whole.
    requests: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Provider {
    async fn new(says: &str, before: impl Fn() + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let body =
            json!({ "choices": [{ "message": { "role": "assistant", "content": says } }] }).to_string();
        let seen = requests.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut part = [0; 4096];
                loop {
                    let count = stream.read(&mut part).await.unwrap();
                    request.extend_from_slice(&part[..count]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let head = head.to_lowercase();
                    let length = head.lines().find_map(|line| line.strip_prefix("content-length: "));
                    if count == 0 || body.len() >= length.unwrap().parse().unwrap() {
                        break;
                    }
                }
                seen.lock().unwrap().push(String::from_utf8(request).unwrap());
                before();
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all((head + &body).as_bytes()).await;
            }
        });
        Self { url, requests }
    }

    /// What was sent as the question, and how many requests there were.
    fn question(&self) -> (Value, usize) {
        let requests = self.requests.lock().unwrap();
        let body = requests.last().unwrap().split_once("\r\n\r\n").unwrap().1;
        let body: Value = serde_json::from_str(body).unwrap();
        let question = body["messages"][1]["content"].as_str().unwrap();
        (serde_json::from_str(question).unwrap(), requests.len())
    }
}

/// Two branches that changed the same line of `folder of mine/cart.txt`, with
/// other text around it, and another file.
fn conflicted(tmp: &TempDir) -> PathBuf {
    let repo = init_repo(tmp);
    std::fs::create_dir(repo.join("folder of mine")).unwrap();
    let write = |line: &str| {
        let far: String = (0..40).map(|at| format!("far {at}\n")).collect();
        let words = format!("{far}above\n{line}\nbelow\n");
        std::fs::write(repo.join("folder of mine/cart.txt"), words).unwrap();
        std::fs::write(repo.join("both.txt"), format!("{line}\n")).unwrap();
        git(&repo, &["add", "folder of mine"]);
    };
    write("base");
    git(&repo, &["commit", "-q", "-m", "a message"]);
    git(&repo, &["checkout", "-q", "-b", "side"]);
    write("theirs");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "a message"]);
    git(&repo, &["checkout", "-q", "main"]);
    write("ours");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "a message"]);
    let merge = std::process::Command::new("git").args(["merge", "-q", "side"]).current_dir(&repo).output();
    assert_eq!(merge.unwrap().status.code(), Some(1));
    repo
}

/// The settings belong to the whole process, so the tests here take turns.
async fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::const_new(());
    TURN.lock().await
}

fn choose(core: &Core, name: &str, url: &str) -> ProfileId {
    let profile = ProfileId::from(core.list_profiles().unwrap().active);
    let models = vec!["a-model".to_string(), "another".to_string()];
    core.ai_save_provider(profile.clone(), name.into(), url.into(), models, None, Some(KEY.into())).unwrap();
    core.ai_set_instructions(profile.clone(), "Prefer short lines.".into()).unwrap();
    core.ai_set_active(profile.clone(), Some(name.into())).unwrap();
    profile
}

async fn stages(core: &Core, path: &str, file: &str) -> Stages {
    match core.repo_to_merge(path.into(), file.into(), false).await.unwrap() {
        MergeText::Text(text) => text.stages,
        other => panic!("{other:?}"),
    }
}

fn open(number: u32) -> OpenConflict {
    let one = |line: &str| vec![line.to_string()];
    OpenConflict {
        number,
        before: one("above"),
        ours: one("ours"),
        ancestor: None,
        theirs: one("theirs"),
        after: one("below"),
    }
}

const FILE: &str = "folder of mine/cart.txt";
const GOOD: &str = r#"{"conflict": 3, "lines": ["both"], "reason": "why"}"#;

#[tokio::test(flavor = "multi_thread")]
async fn only_the_conflicts_go_to_the_provider() {
    let _turn = turn().await;
    let tmp = TempDir::new().unwrap();
    let path = text(&conflicted(&tmp));
    let (core, _) = core();
    let provider = Provider::new(GOOD, || {}).await;
    let profile = choose(&core, "sent", &provider.url);
    let stages = stages(&core, &path, FILE).await;

    let mut long = open(4);
    long.ours = vec!["x".repeat(gud_ai::MAX_QUESTION)];
    let open = vec![open(3), long];
    let solved = core.ai_solve_conflicts(profile, path.clone(), FILE.into(), stages, open).await.unwrap();
    let lines = vec!["both".to_string()];
    assert_eq!(solved.answers, [(3, Answer::Lines { lines, reason: Some("why".into()) })]);
    assert_eq!(solved.too_long, [4]);

    // The ancestor comes from Git, for the markers in the folder do not have it.
    let conflict = json!({
        "conflict": 3, "before": ["above"], "ours": ["ours"], "ancestor": ["base"],
        "theirs": ["theirs"], "after": ["below"],
    });
    let (question, count) = provider.question();
    assert_eq!(question, json!({ "file": "cart.txt", "conflicts": [conflict] }));
    assert_eq!(count, 1);
    let request = provider.requests.lock().unwrap()[0].clone();
    assert!(request.contains("a-model") && request.contains("Prefer short lines."), "{request}");
    let me = std::env::var("USERNAME").unwrap_or_else(|_| "nobody".into());
    for private in
        ["folder of mine", "far ", "a message", "Test Author", "test.invalid", "both.txt", &path, &me]
    {
        assert!(!request.contains(private), "{private} in {request}");
    }
    // Neither the file nor the index has changed.
    let words = std::fs::read_to_string(std::path::Path::new(&path).join(FILE)).unwrap();
    assert!(words.contains("<<<<<<<"), "{words}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_both_sides_added_has_no_ancestor() {
    let _turn = turn().await;
    let tmp = TempDir::new().unwrap();
    let path = text(&conflicted(&tmp));
    let (core, _) = core();
    let provider = Provider::new("I cannot do that.", || {}).await;
    let profile = choose(&core, "added", &provider.url);
    let stages = stages(&core, &path, "both.txt").await;
    let open = vec![open(3)];
    let solved = core.ai_solve_conflicts(profile, path, "both.txt".into(), stages, open).await.unwrap();
    assert_eq!(solved.answers, [(3, Answer::Unusable)]);
    assert_eq!(provider.question().0["conflicts"][0]["ancestor"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_about_another_conflict_is_dropped() {
    let _turn = turn().await;
    let tmp = TempDir::new().unwrap();
    let repo = conflicted(&tmp);
    let path = text(&repo);
    let (core, _) = core();
    let solve = repo.clone();
    let provider = Provider::new(GOOD, move || git(&solve, &["add", "-A"])).await;
    let profile = choose(&core, "dropped", &provider.url);
    let stages = stages(&core, &path, FILE).await;
    let ask =
        || core.ai_solve_conflicts(profile.clone(), path.clone(), FILE.into(), stages.clone(), vec![open(3)]);
    // It was solved while the provider worked.
    assert_eq!(ask().await.err().unwrap(), OTHER_CONFLICT);
    // By now nobody asks at all.
    assert_eq!(ask().await.err().unwrap(), OTHER_CONFLICT);
    assert_eq!(provider.question().1, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_when_nothing_fits_or_the_profile_is_another() {
    let _turn = turn().await;
    let tmp = TempDir::new().unwrap();
    let path = text(&conflicted(&tmp));
    let (core, _) = core();
    let provider = Provider::new(GOOD, || {}).await;
    let profile = choose(&core, "fits", &provider.url);
    let stages = stages(&core, &path, FILE).await;
    let mut long = open(3);
    long.theirs = vec!["x".repeat(gud_ai::MAX_QUESTION)];
    let ask = |of, open| core.ai_solve_conflicts(of, path.clone(), FILE.into(), stages.clone(), vec![open]);
    let solved = ask(profile, long).await.unwrap();
    assert_eq!((solved.answers, solved.too_long), (vec![], vec![3]));
    assert_eq!(ask("another".to_string().into(), open(3)).await.err().unwrap(), OTHER_PROFILE);
    assert_eq!(provider.requests.lock().unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_comes_back_nowhere() {
    let _turn = turn().await;
    let tmp = TempDir::new().unwrap();
    let path = text(&conflicted(&tmp));
    let (core, _) = core();
    let says = json!({ "conflict": 3, "lines": [KEY], "reason": format!("The key is {KEY}") });
    let provider = Provider::new(&says.to_string(), || {}).await;
    let profile = choose(&core, "key", &provider.url);
    let stages = stages(&core, &path, FILE).await;
    let solved = core.ai_solve_conflicts(profile, path, FILE.into(), stages, vec![open(3)]).await;
    let error = solved.err().unwrap();
    assert!(error.contains("its key") && !error.contains(KEY), "{error}");
    let head = format!("bearer {KEY}");
    assert!(provider.requests.lock().unwrap()[0].to_lowercase().contains(&head));
}
