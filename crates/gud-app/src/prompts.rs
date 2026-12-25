//! PromptHub — bridges `ask_pass` socket requests to the UI (Phase 2).
//!
//! Flow: `gud-askpass` connects on the `ask_pass` domain → the handler
//! registers a pending prompt and emits `gud://prompt` → the UI shows a
//! modal → the user answers → the `prompt_answer` command resolves the
//! oneshot → the credential flows back to the helper → git continues.
//!
//! Fast path: when a credential is already stored in the OS credential
//! store for this (kind, target), the prompt is answered automatically
//! without bothering the user (remembered credentials are reused).
//!
//! Only what works is remembered: an answer with "Remember" is kept until its
//! git command ends, stored when that succeeded and nobody refused the answer,
//! and dropped otherwise. When a sign-in with a stored credential is refused,
//! the credential is deleted, so that the next prompt asks. Settings list what
//! is stored and can forget it.
//!
//! Prompts time out after [`PROMPT_TIMEOUT`] instead of living forever, so an ignored modal
//! fails the git command instead of hanging it indefinitely.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gud_git::CommandWatcher;
use gud_ipc::protocol::{AskPassRequest, PromptKind, Response, DOMAIN_ASK_PASS};
use gud_store::{is_valid_id, Vault};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::account::Account;
use crate::core::WeakCore;
use crate::events::{Event, EventSink};
use crate::waiting::{Question, Waiting};
use crate::{Core, ProfileId};

/// How long to wait for a user answer before failing the git command.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Prompt shown in the UI (event payload + `prompt_pending` result).
#[derive(Debug, Clone, Serialize)]
pub struct PromptInfo {
    pub session_id: String,
    pub kind: PromptKind,
    pub url_or_key: Option<String>,
    pub command_id: Option<String>,
}

/// How a prompt ended.
#[derive(Clone)]
pub enum Outcome {
    Answered(String),
    Cancelled,
    TimedOut,
}

/// By hand, so that no log or panic message ever shows the answer.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Answered(_) => "Answered(..)",
            Self::Cancelled => "Cancelled",
            Self::TimedOut => "TimedOut",
        })
    }
}

/// The profile a git command was started in: the executor puts it in front
/// of the command id. Switching profile while a fetch runs must not hand it
/// the other profile's password. None when it was not known which one is
/// active, and for an id GitGud does not give: then only the user can answer,
/// and nothing is remembered.
#[allow(clippy::disallowed_methods)] // the id knows the profile
fn vault_of(command_id: Option<&str>) -> Option<Vault> {
    let (profile, _) = command_id?.split_once('/')?;
    is_valid_id(profile).then(|| Vault::new(profile))
}

/// An answer git was given. Not to be printed.
#[derive(Clone)]
struct Answer {
    kind: &'static str,
    target: String,
    secret: String,
    /// The programs that got it.
    askers: Vec<u32>,
    /// One of them has asked again.
    refused: bool,
}

impl Answer {
    /// Whether the program that asks has had this already, so that it is wrong.
    /// When it is not known who asks, that is only certain for a passphrase:
    /// `ssh` asks for one three times.
    fn comes_back(&self, asker: u32) -> bool {
        match asker {
            0 => self.kind == PromptKind::Passphrase.as_str(),
            _ => self.askers.contains(&asker),
        }
    }

    /// Whether this did not let git in: it was asked for again, or git says so
    /// in `stderr`.
    fn was_refused(&self, stderr: &str) -> bool {
        if self.refused {
            return true;
        }
        // What a server prints about servers of its own does not count.
        let mut lines = stderr.split(['\n', '\r']).filter(|line| !line.starts_with("remote:"));
        if self.kind == PromptKind::Passphrase.as_str() {
            // ssh and ssh-keygen.
            return lines
                .any(|line| line.contains("Permission denied (") || line.contains("incorrect passphrase"));
        }
        lines.any(|line| {
            // Git names the repository, but no proxy that refused.
            line.contains("error: 407") || line.contains("response 407") || {
                let refused = line.split_once("Authentication failed for '").and_then(|(_, url)| server(url));
                refused.is_some_and(|refused| {
                    server(&self.target).is_some_and(|asked| asked.eq_ignore_ascii_case(refused))
                })
            }
        })
    }
}

/// Host and port of an address, without the user in front of them.
fn server(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '\'']).next()?;
    Some(authority.rsplit_once('@').map_or(authority, |(_, server)| server))
}

/// What a git command that still runs was given.
#[derive(Default)]
struct Given {
    /// Typed, and to be remembered if it works.
    typed: Vec<Answer>,
    /// Remembered from before.
    stored: Vec<Answer>,
    /// Which program asks what the user has not answered yet, by session id.
    asking: HashMap<String, u32>,
}

impl Given {
    /// The answer to a question like one before, unless it was a wrong one.
    fn again(&mut self, kind: &str, target: &str, asker: u32) -> Option<String> {
        let answers = self.typed.iter_mut().chain(&mut self.stored);
        for answer in answers.filter(|answer| (answer.kind, &*answer.target) == (kind, target)) {
            if answer.comes_back(asker) {
                answer.refused = true;
            }
            if !answer.refused {
                answer.askers.push(asker);
                return Some(answer.secret.clone());
            }
        }
        None
    }

    /// Whether nobody needs to try `secret` any more.
    fn refused(&self, kind: &str, target: &str, secret: &str) -> bool {
        let mut answers = self.typed.iter().chain(&self.stored);
        answers.any(|answer| {
            answer.refused && (answer.kind, &*answer.target, &*answer.secret) == (kind, target, secret)
        })
    }
}

impl Question for PromptInfo {
    fn session_id(&self) -> &str {
        &self.session_id
    }

    fn command_id(&self) -> Option<&str> {
        self.command_id.as_deref()
    }

    fn event(&self) -> Event {
        Event::Prompt(self.clone())
    }
}

fn unknown(session_id: &str) -> String {
    format!("no pending prompt for session {session_id}")
}

pub struct PromptHub {
    waiting: Waiting<PromptInfo, Outcome>,
    /// By command id, from the start of the command to its end.
    given: Mutex<HashMap<String, Given>>,
}

impl Default for PromptHub {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptHub {
    pub fn new() -> Self {
        Self { waiting: Waiting::new(PROMPT_TIMEOUT), given: Mutex::default() }
    }

    /// Test seam: shorter timeout.
    #[cfg(test)]
    fn with_timeout(timeout: Duration) -> Self {
        Self { waiting: Waiting::new(timeout), given: Mutex::default() }
    }

    /// Prompts awaiting an answer (UI rehydration on startup).
    pub async fn pending_list(&self) -> Vec<PromptInfo> {
        self.waiting.questions()
    }

    fn given(&self) -> MutexGuard<'_, HashMap<String, Given>> {
        self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From here on, what the command is given is kept.
    fn git_started(&self, command_id: &str) {
        self.given().insert(command_id.into(), Given::default());
    }

    /// What the command was given. Nothing is kept about it any more.
    fn take_given(&self, command_id: &str) -> Option<Given> {
        self.given().remove(command_id)
    }

    /// User answered. With `remember`, and if the prompt has an addressable
    /// target, the answer is stored once the git command has succeeded.
    pub async fn answer(&self, session_id: &str, value: String, remember: bool) -> Result<(), String> {
        let (prompt, git) = self.take(session_id)?;
        // Before git hears it: the command can end right after.
        if let (true, Some(target), Some(command)) = (remember, prompt.url_or_key, &prompt.command_id) {
            if let Some(given) = self.given().get_mut(command) {
                let askers = vec![given.asking.remove(session_id).unwrap_or(0)];
                let (kind, secret) = (prompt.kind.as_str(), value.clone());
                given.typed.push(Answer { kind, target, secret, askers, refused: false });
            }
        }
        git.send(Outcome::Answered(value)).map_err(|_| unknown(session_id))
    }

    /// Err when unknown (answered elsewhere or gone first).
    fn take(&self, session_id: &str) -> Result<(PromptInfo, oneshot::Sender<Outcome>), String> {
        self.waiting.take(session_id).ok_or_else(|| unknown(session_id))
    }

    /// The answer to a question nobody has to be asked. A command that asks
    /// twice, such as a fetch from two remotes on one server, gets what was
    /// typed the first time, unless that was wrong.
    fn known(&self, req: &AskPassRequest) -> Option<String> {
        let (kind, target) = (req.kind.as_str(), req.url_or_key.as_deref()?);
        let command = req.command_id.as_deref()?;
        let asker = req.ppid;
        let again = self.given().get_mut(command).and_then(|given| given.again(kind, target, asker));
        if again.is_some() {
            return again;
        }
        let secret = vault_of(Some(command))?.get(kind, target)?;
        if let Some(given) = self.given().get_mut(command) {
            if given.refused(kind, target, &secret) {
                return None;
            }
            let answer = Answer {
                kind,
                target: target.into(),
                secret: secret.clone(),
                askers: vec![asker],
                refused: false,
            };
            given.stored.push(answer);
        }
        Some(secret)
    }

    /// User cancelled (or the modal was dismissed).
    pub async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.take(session_id)?.1.send(Outcome::Cancelled).map_err(|_| unknown(session_id))
    }

    /// Full request path: credential-store fast path, else register +
    /// emit + await the UI (with timeout).
    pub async fn request(&self, events: &dyn EventSink, req: AskPassRequest) -> Outcome {
        // Fast path: remembered credential answers the prompt silently.
        if let Some(secret) = self.known(&req) {
            return Outcome::Answered(secret);
        }

        let info = PromptInfo {
            session_id: req.session_id,
            kind: req.kind,
            url_or_key: req.url_or_key,
            command_id: req.command_id,
        };
        if let Some(command) = &info.command_id {
            if let Some(given) = self.given().get_mut(command) {
                given.asking.insert(info.session_id.clone(), req.ppid);
            }
        }
        self.waiting.ask(events, info).await.unwrap_or(Outcome::TimedOut)
    }
}

/// `ask_pass` domain handler: parse the request, route to the hub.
pub struct AskPassHandler {
    events: Arc<dyn EventSink>,
    hub: Arc<PromptHub>,
}

impl AskPassHandler {
    pub fn new(events: Arc<dyn EventSink>, hub: Arc<PromptHub>) -> Self {
        Self { events, hub }
    }
}

impl gud_ipc::server::DomainHandler for AskPassHandler {
    async fn handle(&self, domain: &str, request: Value) -> Response {
        if domain != DOMAIN_ASK_PASS {
            return Response::err(format!("domain not allowed: {domain}"));
        }
        let req: AskPassRequest = match serde_json::from_value(request) {
            Ok(r) => r,
            Err(e) => return Response::err(format!("bad askpass request: {e}")),
        };
        match self.hub.request(&*self.events, req).await {
            Outcome::Answered(v) => Response::ok(json!(v)),
            Outcome::Cancelled => Response::err("the question for a password was cancelled"),
            Outcome::TimedOut => Response::err("the question for a password was not answered in time"),
        }
    }
}

/// Tells the core which git commands run and how they end.
pub(crate) struct GitWatcher(pub WeakCore);

impl std::fmt::Debug for GitWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GitWatcher")
    }
}

impl CommandWatcher for GitWatcher {
    fn started(&self, command_id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.hub().git_started(command_id);
        }
    }

    fn exited(&self, command_id: &str) {
        let Some(core) = self.0.upgrade() else { return };
        core.hub().waiting.git_exited(command_id);
        core.rebase_hub().waiting.git_exited(command_id);
        core.editor_hub().waiting.git_exited(command_id);
    }

    fn ended(&self, command_id: &str, code: Option<i32>, stderr: &str) {
        let Some(core) = self.0.upgrade() else { return };
        core.hub().waiting.git_ended(command_id);
        core.rebase_hub().waiting.git_ended(command_id);
        core.editor_hub().waiting.git_ended(command_id);
        let given = core.hub().take_given(command_id);
        if let (Some(given), Some(vault)) = (given, vault_of(Some(command_id))) {
            core.remember_or_forget(&vault, given, code == Some(0), stderr);
        }
    }
}

impl Core {
    /// Stores what was typed and worked, and deletes what was stored and does
    /// not work any more. Best effort: neither is worth failing the command.
    /// Nothing is stored for a profile that is gone, nor while there are no
    /// settings to note it in: deleting the profile would leave it behind.
    fn remember_or_forget(&self, vault: &Vault, given: Given, succeeded: bool, stderr: &str) {
        let Given { mut typed, mut stored, .. } = given;
        // A command can succeed although a server refused: a commit does not
        // care about what its hook fetches.
        typed.retain(|answer| succeeded && !answer.was_refused(stderr));
        stored.retain(|answer| answer.was_refused(stderr));
        if typed.is_empty() && stored.is_empty() {
            return;
        }
        // Kept to the end, so that nobody deletes the profile meanwhile.
        let Ok(profiles) = self.profiles().lock() else { return };
        let noted = |result: Result<(), String>| {
            if let Err(e) = result {
                eprintln!("GitGud: could not note which credentials are stored: {e}");
            }
        };
        if profiles.get(vault.profile()).is_some() && self.loaded().is_ok() {
            for Answer { kind, target, secret, .. } in typed {
                match vault.set(kind, &target, &secret) {
                    Ok(()) => {
                        noted(self.note_with(&profiles, vault.profile(), about(kind, &target), move |s| {
                            s.note_remembered(kind, &target)
                        }))
                    }
                    Err(e) => eprintln!("GitGud: could not store credential: {e}"),
                }
            }
        }
        for Answer { kind, target, secret, .. } in stored {
            // Another command may have stored a better one meanwhile.
            if vault.get(kind, &target).is_some_and(|now| now != secret) {
                continue;
            }
            match vault.forget(kind, &target) {
                Ok(()) => noted(self.note_with(&profiles, vault.profile(), about(kind, &target), move |s| {
                    s.note_forgotten(kind, &target)
                })),
                Err(e) => eprintln!("GitGud: could not delete credential: {e}"),
            }
        }
    }

    /// Pending credential prompts (UI rehydration on startup).
    pub async fn prompt_pending(&self) -> Result<Vec<PromptInfo>, String> {
        Ok(self.hub().pending_list().await)
    }

    /// User answered a prompt. With `remember` the credential goes to the OS
    /// credential store once git has succeeded with it, and answers future
    /// prompts for the same target.
    pub async fn prompt_answer(
        &self,
        session_id: String,
        value: String,
        remember: Option<bool>,
    ) -> Result<(), String> {
        self.hub().answer(&session_id, value, remember.unwrap_or(false)).await
    }

    /// User cancelled a prompt (the git command fails cleanly).
    pub async fn prompt_cancel(&self, session_id: String) -> Result<(), String> {
        self.hub().cancel(&session_id).await
    }

    /// Deletes a credential `profile` remembers (kind: `u`/`pw`/`p`,
    /// target: the URL or key path), so that git asks for it again.
    pub fn forget_credential(&self, profile: ProfileId, kind: String, target: String) -> Result<(), String> {
        let mut settings = self.settings_of(&profile)?;
        Account::of(&settings).vault().forget(&kind, &target).map_err(|e| e.to_string())?;
        self.change_settings(&mut settings, |s| s.note_forgotten(&kind, &target))
    }
}

/// What a note about a stored credential is about. The last one counts.
fn about(kind: &str, target: &str) -> String {
    format!("{kind} for {target}")
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // they look whether secrets are where they belong
mod tests {
    use gud_store::DEFAULT_PROFILE;

    use super::*;
    use crate::waiting::tests::Sent;

    fn req(session: &str, kind: PromptKind, target: Option<&str>) -> AskPassRequest {
        AskPassRequest {
            session_id: session.into(),
            ppid: 0,
            kind,
            url_or_key: target.map(Into::into),
            command_id: Some("cmd-1".into()),
        }
    }

    /// No-op emit: hub logic without an interface.
    async fn request(hub: &PromptHub, req: AskPassRequest) -> Outcome {
        hub.request(&Sent::default(), req).await
    }

    /// Spawn `request` on a task and wait until the hub shows a pending
    /// prompt (or the test fails by timeout).
    async fn spawn_and_wait(hub: Arc<PromptHub>, req: AskPassRequest) -> tokio::task::JoinHandle<Outcome> {
        let hub_task = hub.clone();
        let handle = tokio::spawn(async move { request(&hub_task, req).await });
        for _ in 0..500 {
            if !hub.pending_list().await.is_empty() {
                return handle;
            }
            tokio::task::yield_now().await;
        }
        panic!("prompt was never registered");
    }

    #[tokio::test]
    async fn prompt_resolved_by_answer() {
        let hub = Arc::new(PromptHub::new());
        let waiter = spawn_and_wait(hub.clone(), req("s-ans", PromptKind::Password, None)).await;
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.answer("s-ans", "hunter2".into(), false).await.unwrap();
        assert!(matches!(waiter.await.unwrap(), Outcome::Answered(v) if v == "hunter2"));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn prompt_resolved_by_cancel() {
        let hub = Arc::new(PromptHub::new());
        let waiter = spawn_and_wait(hub.clone(), req("s-cancel", PromptKind::Username, None)).await;
        hub.cancel("s-cancel").await.unwrap();
        assert!(matches!(waiter.await.unwrap(), Outcome::Cancelled));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn unknown_session_errors() {
        let hub = PromptHub::new();
        assert!(hub.cancel("nope").await.is_err());
        assert!(hub.answer("nope", "x".into(), false).await.is_err());
    }

    #[tokio::test]
    async fn timeout_fails_the_prompt() {
        let hub = Arc::new(PromptHub::with_timeout(Duration::from_millis(30)));
        let outcome = request(&hub, req("s-timeout", PromptKind::Passphrase, None)).await;
        assert!(matches!(outcome, Outcome::TimedOut));
        // The pending entry is cleaned up.
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn duplicate_session_replaces_earlier_prompt() {
        let hub = Arc::new(PromptHub::new());
        let first = spawn_and_wait(hub.clone(), req("dup", PromptKind::Username, None)).await;
        let second = spawn_and_wait(hub.clone(), req("dup", PromptKind::Username, None)).await;
        // The second registration overwrites the first entry and drops its
        // sender, so awaiting `first` synchronizes on that overwrite —
        // the map state alone can't distinguish "replaced" from "pending".
        assert!(matches!(first.await.unwrap(), Outcome::TimedOut));
        assert_eq!(hub.pending_list().await.len(), 1);
        hub.cancel("dup").await.unwrap();
        assert!(matches!(second.await.unwrap(), Outcome::Cancelled));
        assert!(hub.pending_list().await.is_empty());
    }

    #[tokio::test]
    async fn stored_credential_answers_silently() {
        gud_store::credentials::use_memory();
        let target = format!("https://hub-fastpath-{}.invalid", std::process::id());
        Vault::new(DEFAULT_PROFILE).set("pw", &target, "stored-secret").unwrap();
        let hub = PromptHub::new();
        let question = AskPassRequest {
            command_id: Some(format!("{DEFAULT_PROFILE}/cmd-1")),
            ..req("s-fast", PromptKind::Password, Some(&target))
        };
        let outcome = request(&hub, question).await;
        let _ = Vault::new(DEFAULT_PROFILE).delete("pw", &target);
        assert!(matches!(outcome, Outcome::Answered(v) if v == "stored-secret"));
    }

    #[tokio::test]
    async fn nothing_is_kept_about_a_command_that_is_over() {
        gud_store::credentials::use_memory();
        let hub = Arc::new(PromptHub::new());
        hub.git_started("cmd-1");
        let question = req("s-given", PromptKind::Password, Some("https://given.invalid"));
        let waiter = spawn_and_wait(hub.clone(), question).await;
        hub.answer("s-given", "hunter2".into(), true).await.unwrap();
        waiter.await.unwrap();
        assert_eq!(hub.take_given("cmd-1").map(|given| given.typed.len()), Some(1));
        assert!(hub.given().is_empty(), "every git command would leave something behind");
    }

    /// What a program is told that asks for `target` in the command `default/1`.
    /// `typed` is what the user types and wants remembered; the second value
    /// tells whether anybody was asked.
    async fn tell(hub: &Arc<PromptHub>, kind: PromptKind, asker: u32, typed: &str) -> (String, bool) {
        let question = AskPassRequest {
            command_id: Some("default/1".into()),
            ppid: asker,
            ..req("s", kind, Some("https://again.invalid"))
        };
        let answer = tokio::spawn({
            let hub = hub.clone();
            async move { request(&hub, question).await }
        });
        let mut asked = false;
        while !answer.is_finished() {
            asked |= hub.answer("s", typed.into(), true).await.is_ok();
            tokio::task::yield_now().await;
        }
        let Outcome::Answered(secret) = answer.await.unwrap() else { panic!("no answer") };
        (secret, asked)
    }

    #[tokio::test]
    async fn only_an_answer_that_was_not_refused_is_used_again() {
        use PromptKind::{Passphrase, Password};
        gud_store::credentials::use_memory();
        let told = |secret: &str, asked| (secret.to_string(), asked);
        for kind in [Passphrase, Password] {
            let hub = Arc::new(PromptHub::new());
            hub.git_started("default/1");
            assert_eq!(tell(&hub, kind, 7, "typo").await, told("typo", true));
            assert_eq!(tell(&hub, kind, 7, "right").await, told("right", true));
            assert_eq!(tell(&hub, kind, 8, "-").await, told("right", false), "another program");
            assert_eq!(tell(&hub, kind, 9, "-").await, told("right", false));
            let given = hub.take_given("default/1").unwrap();
            let kept = |answer: &&Answer| !answer.was_refused("");
            assert_eq!(
                given.typed.iter().filter(kept).map(|answer| &*answer.secret).collect::<Vec<_>>(),
                ["right"]
            );

            // A stored one that is wrong does not come back once it was refused.
            hub.git_started("default/1");
            let vault = Vault::new(DEFAULT_PROFILE);
            vault.set(kind.as_str(), "https://again.invalid", "outdated").unwrap();
            assert_eq!(tell(&hub, kind, 7, "-").await, told("outdated", false));
            assert_eq!(tell(&hub, kind, 7, "typo").await, told("typo", true));
            assert_eq!(tell(&hub, kind, 7, "right").await, told("right", true));
            assert_eq!(tell(&hub, kind, 8, "-").await, told("right", false));
            vault.delete(kind.as_str(), "https://again.invalid").unwrap();
            assert!(hub.take_given("default/1").unwrap().stored[0].was_refused(""));
        }
        // Two programs that take turns, as in a parallel fetch.
        let hub = Arc::new(PromptHub::new());
        hub.git_started("default/1");
        assert_eq!(tell(&hub, Passphrase, 7, "typo").await, told("typo", true));
        assert_eq!(tell(&hub, Passphrase, 8, "-").await, told("typo", false));
        assert_eq!(tell(&hub, Passphrase, 7, "right").await, told("right", true));
        assert_eq!(tell(&hub, Passphrase, 8, "-").await, told("right", false));
        // Nobody knows who asks: a typo is worse than being asked twice.
        let hub = Arc::new(PromptHub::new());
        hub.git_started("default/1");
        assert_eq!(tell(&hub, Passphrase, 0, "typo").await, told("typo", true));
        assert_eq!(tell(&hub, Passphrase, 0, "right").await, told("right", true));
        assert_eq!(tell(&hub, Password, 0, "one").await, told("one", true));
        assert_eq!(tell(&hub, Password, 0, "-").await, told("one", false));
    }

    #[test]
    fn a_refused_answer_is_one_for_the_server_that_refused() {
        let refused = |kind, target: &str, stderr: &str| {
            let secret = String::new();
            Answer { kind, target: target.into(), secret, askers: vec![0], refused: false }
                .was_refused(stderr)
        };
        let text = "remote: Denied\nfatal: Authentication failed for 'https://Git.test:8443/a/b.git/'\n";
        for target in
            ["https://git.test:8443", "https://ann@git.test:8443", "https://a@b.c@git.test:8443/a/b"]
        {
            assert!(refused("pw", target, text), "{target}");
        }
        for target in ["https://git.test", "https://other.test:8443", "git.test:8443", ""] {
            assert!(!refused("pw", target, text), "{target}");
        }
        let two = "fatal: Authentication failed for 'https://a.test/x/'\nfatal: Authentication failed for 'https://b.test/x/'";
        assert!(refused("u", "https://b.test", two));
        for other in
            ["", "fatal: unable to access 'https://git.test:8443/a/': error: 403", "! [rejected] main"]
        {
            assert!(!refused("pw", "https://git.test:8443", other), "{other}");
        }
        assert!(refused("pw", "http://ann@proxy:8080", "CONNECT tunnel failed, response 407"));

        // The server's own words, which git only passes on.
        assert!(!refused(
            "pw",
            "https://git.test:8443",
            "remote: mirror: The requested URL returned error: 407"
        ));

        assert!(refused("p", "C:/keys/id", "git@git.test: Permission denied (publickey).\n"));
        assert!(!refused("p", "C:/keys/id", text));
        assert!(!refused("pw", "https://git.test", "git@git.test: Permission denied (publickey).\n"));
    }

    #[test]
    fn the_answer_is_not_printed() {
        let printed = format!("{:?}", Outcome::Answered("hunter2".into()));
        assert!(printed.starts_with("Answered") && !printed.contains("hunter2"), "{printed}");
    }

    #[test]
    fn prompts_belong_to_the_profile_that_started_git() {
        assert_eq!(vault_of(Some("work/1b4e28ba")), Some(Vault::new("work")));
        // The third is what a shell of Git for Windows made of the one before.
        for unknown in ["Unknown/1b4e28ba", "/1b4e28ba", "C:/Program Files/Git/1b4e28ba", "1b4e28ba"] {
            assert_eq!(vault_of(Some(unknown)), None, "{unknown}");
        }
        assert_eq!(vault_of(None), None);
    }
}
