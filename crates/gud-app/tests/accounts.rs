//! Accounts while something else happens: the profile is switched or deleted
//! before the provider answers, a second sign-in starts, or nobody waits any
//! more. The provider is a server in this file; nothing leaves the computer.
#![allow(clippy::disallowed_methods)] // looks into the vault of each profile

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use common::{git, text, until, Events};
use gud_app::account::{
    AI_NAME_TAKEN, AI_SHARED_KEY, KEY_FOR_OTHER_SERVER, NEW_COMMITS, OTHER_ACCOUNT, OTHER_PROFILE,
    OTHER_SERVER, UNKNOWN_COMMITS,
};
use gud_app::addresses::{set_addresses, Addresses};
use gud_app::ai::AiConfigView;
use gud_app::lifecycle::handover::{switch, Leaving, Refused};
use gud_app::lifecycle::interface::Interface;
use gud_app::remotes::RemoteOpOutput;
use gud_app::sign_in::{GitHubAddresses, GitLabAddresses};
use gud_app::{Core, Event, ProfileId, RunningKind, ADDRESS_WITH_LOGIN};
use gud_git::StoppedKind;
use gud_integrations::oauth::{OAUTH_CALLBACK_PATH, OAUTH_CALLBACK_PORT};
use gud_integrations::RepoRef;
use gud_store::ai::ProviderConfig;
use gud_store::credentials::{set_stuck, PROVIDERS};
use gud_store::{Login, ProfileDraft, Settings, UiSettings, Vault};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, MutexGuard};
use tokio::task::JoinHandle;

/// Settings and addresses belong to the whole process, so the tests here take
/// turns, and each starts with an empty settings folder and no login.
async fn fresh() -> (MutexGuard<'static, ()>, Core, Arc<Events>) {
    static TURN: Mutex<()> = Mutex::const_new(());
    let turn = TURN.lock().await;
    let folder = common::config();
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let (core, events) = common::core();
    for provider in PROVIDERS {
        // There may be none.
        let _ = Vault::new(active(&core).as_str()).delete_token(provider);
    }
    (turn, core, events)
}

fn active(core: &Core) -> ProfileId {
    core.list_profiles().unwrap().active.into()
}

/// The id of a new profile. It does not become the active one.
fn add_profile(core: &Core, name: &str) -> String {
    let draft =
        ProfileDraft { name: name.into(), color: "blue".into(), git_name: "".into(), git_email: "".into() };
    core.create_profile(draft).unwrap().profiles.pop().unwrap().id
}

async fn soon<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), what).await.expect("nothing happened")
}

async fn done<T>(task: JoinHandle<T>) -> T {
    soon(task).await.unwrap()
}

async fn listen() -> (TcpListener, String) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    (server, address)
}

/// The next request, and the connection that waits for its answer.
async fn request(server: &TcpListener) -> (String, TcpStream) {
    let (mut connection, _) = soon(server.accept()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(soon(connection.read_u8()).await.unwrap());
    }
    let mut text = String::from_utf8(head).unwrap();
    let length = text.lines().find_map(|line| line.strip_prefix("content-length: "));
    let mut body = vec![0; length.map_or(0, |n| n.parse().unwrap())];
    soon(connection.read_exact(&mut body)).await.unwrap();
    text.push_str(&String::from_utf8(body).unwrap());
    (text, connection)
}

async fn answer(mut connection: TcpStream, body: &str) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
    let text = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    connection.write_all(text.as_bytes()).await.unwrap();
}

/// A repository whose `origin` is o/r at `address`.
fn repo_at(address: &str) -> TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["remote", "add", "origin", &format!("{address}/o/r.git")]);
    repo
}

/// Stands in for github.com. Only for a test that has its turn.
async fn github() -> TcpListener {
    let (server, address) = listen().await;
    let github = GitHubAddresses {
        device_code: format!("{address}/code"),
        token: format!("{address}/token"),
        api: address,
    };
    set_addresses(Addresses { github, ..Addresses::default() });
    server
}

/// The caller goes away while its command is under way.
async fn abandon<T>(caller: JoinHandle<T>) {
    caller.abort();
    assert!(soon(caller).await.is_err_and(|e| e.is_cancelled()), "it was done already");
}

#[tokio::test]
async fn a_token_goes_to_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let asked = core.list_profiles().unwrap().active;
    let other = add_profile(&core, "Asked elsewhere");
    core.hosting_set_server(active(&core), "github".into(), address.clone()).unwrap();

    let connect = tokio::spawn({
        let (core, address) = (core.clone(), address.clone());
        async move { core.github_connect(active(&core), Some(address), " the-token ".into()).await }
    });
    let (head, connection) = request(&server).await;
    assert!(head.starts_with("GET /api/v3/user ") && head.contains("Bearer the-token"), "{head}");
    // GitGud must not end before the token is stored, nor between it and the
    // address.
    let busy = || core.busy().iter().map(|it| it.kind).collect::<Vec<_>>();
    assert_eq!(busy(), [RunningKind::Request]);
    core.switch_profile(other.clone()).unwrap();
    answer(connection, r#"{ "login": "octocat" }"#).await;
    assert_eq!(done(connect).await, Ok("octocat".into()));
    assert_eq!(Vault::new(&asked).token("github").as_deref(), Some("the-token"));
    assert_eq!(Vault::new(&other).token("github"), None);
    assert!(!core.github_token_status(active(&core)));

    // Jira also keeps the address, which has to go the same way.
    let connect = tokio::spawn({
        let (core, address) = (core.clone(), address.clone());
        async move { core.jira_connect(active(&core), address, "".into(), "jira-token".into()).await }
    });
    let (_, connection) = request(&server).await;
    assert_eq!(busy(), [RunningKind::Request]);
    core.switch_profile(asked.clone()).unwrap();
    answer(connection, r#"{ "name": "me", "accountId": "me" }"#).await;
    assert_eq!(done(connect).await, Ok("me".into()));
    let status = core.jira_status(active(&core)).unwrap();
    assert_eq!((status.connected, status.site_url), (false, None));
    core.switch_profile(other).unwrap();
    let status = core.jira_status(active(&core)).unwrap();
    assert_eq!((status.connected, status.site_url), (true, Some(address)));
}

/// The native interface asks from a thread of its own, and goes on at once.
#[tokio::test]
async fn what_is_asked_for_a_profile_never_uses_the_accounts_of_another() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let asked = active(&core);
    let other = add_profile(&core, "Chosen at once");
    core.hosting_set_server(asked.clone(), "github".into(), address.clone()).unwrap();
    let connect = |token: &'static str| {
        let (asked, address) = (asked.clone(), address.clone());
        core.run(move |core| async move { core.github_connect(asked, Some(address), token.into()).await })
    };

    let first = connect("the-token");
    let (head, connection) = request(&server).await;
    assert!(head.contains("Bearer the-token"), "{head}");
    let next = other.clone();
    let switched = core.run_ordered(move |core| core.switch_profile(next));
    let late = connect("late");
    let profile = asked.clone();
    let late_server =
        core.run_ordered(move |core| core.hosting_set_server(profile, "github".into(), "".into()));
    soon(switched).await.unwrap();
    assert_eq!(soon(late).await, Err(OTHER_PROFILE.into()));
    assert_eq!(soon(late_server).await, Err(OTHER_PROFILE.into()));
    answer(connection, r#"{ "login": "octocat" }"#).await;
    assert_eq!(soon(first).await, Ok("octocat".into()));
    assert_eq!(Vault::new(asked.as_str()).token("github").as_deref(), Some("the-token"));
    assert_eq!(Vault::new(&other).token("github"), None);
}

#[tokio::test]
async fn a_token_for_a_profile_that_was_deleted_is_not_stored() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let home = core.list_profiles().unwrap().active;
    let asked = add_profile(&core, "Deleted");
    core.switch_profile(asked.clone()).unwrap();
    core.hosting_set_server(active(&core), "gitlab".into(), address.clone()).unwrap();

    let connect = tokio::spawn({
        let core = core.clone();
        async move { core.gitlab_connect(active(&core), Some(address), "the-token".into()).await }
    });
    let (_, connection) = request(&server).await;
    core.switch_profile(home.clone()).unwrap();
    core.delete_profile(asked.clone()).unwrap();
    answer(connection, r#"{ "username": "me" }"#).await;
    assert_eq!(done(connect).await, Err("this profile no longer exists".into()));
    assert_eq!(Vault::new(&asked).token("gitlab"), None);
    assert_eq!(Vault::new(&home).token("gitlab"), None);
}

#[tokio::test]
async fn a_sign_in_belongs_to_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let server = github().await;
    let other = add_profile(&core, "Without a client ID");
    core.oauth_set_client_id(active(&core), "github".into(), "client".into()).unwrap();

    let mut sign_in = Box::pin({
        let core = core.clone();
        async move { core.oauth_login(active(&core), "github".into()).await }
    });
    // It has only just begun when the profile is switched.
    std::future::poll_fn(|cx| {
        assert!(sign_in.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    core.switch_profile(other).unwrap();
    let mut sign_in = tokio::spawn(sign_in);
    let (head, _connection) = tokio::select! {
        request = request(&server) => request,
        result = &mut sign_in => panic!("it ended without a request: {result:?}"),
    };
    assert!(head.starts_with("POST /code "), "{head}");
    core.oauth_cancel().unwrap();
    assert_eq!(done(sign_in).await, Ok(None));
}

#[tokio::test]
async fn the_token_of_a_sign_in_goes_to_the_profile_that_asked() {
    let (_turn, core, events) = fresh().await;
    let server = github().await;
    let asked = core.list_profiles().unwrap().active;
    let other = add_profile(&core, "Active by then");
    core.oauth_set_client_id(active(&core), "github".into(), "client".into()).unwrap();

    let sign_in = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login(active(&core), "github".into()).await }
    });
    let (asks, connection) = request(&server).await;
    assert!(asks.starts_with("POST /code ") && asks.contains("client_id=client"), "{asks}");
    let page = "https://github.invalid/device";
    let code = format!(
        r#"{{ "device_code": "secret", "user_code": "AB-12", "verification_uri": "{page}", "expires_in": 60, "interval": 0 }}"#
    );
    answer(connection, &code).await;
    let (asks, connection) = request(&server).await;
    assert!(asks.starts_with("POST /token ") && asks.contains("device_code=secret"), "{asks}");
    assert!(
        matches!(&events.0.lock().unwrap()[..], [Event::SignIn { url, code: Some(code), .. }]
            if url == page && code == "AB-12"),
        "the user has to know the code by now"
    );

    // The user approves in the browser, but shows another profile by then.
    core.switch_profile(other.clone()).unwrap();
    answer(connection, r#"{ "access_token": "the-token", "token_type": "bearer" }"#).await;
    let (asks, connection) = request(&server).await;
    assert!(asks.starts_with("GET /user ") && asks.contains("Bearer the-token"), "{asks}");
    answer(connection, r#"{ "login": "octocat" }"#).await;
    assert_eq!(done(sign_in).await, Ok(Some("octocat".into())));
    assert_eq!(Vault::new(&asked).token("github").as_deref(), Some("the-token"));
    assert_eq!(Vault::new(&other).token("github"), None);
}

#[tokio::test]
async fn a_second_sign_in_ends_the_first() {
    let (_turn, core, events) = fresh().await;
    let server = github().await;
    core.oauth_set_client_id(active(&core), "github".into(), "client".into()).unwrap();
    let sign_in = || {
        let core = core.clone();
        tokio::spawn(async move { core.oauth_login(active(&core), "github".into()).await })
    };

    let first = sign_in();
    let (head, _first_connection) = request(&server).await;
    assert!(head.starts_with("POST /code "), "{head}");
    assert!(!first.is_finished());

    let second = sign_in();
    assert_eq!(done(first).await, Ok(None));
    let (_, _second_connection) = request(&server).await;
    assert!(!second.is_finished(), "only the first one ends");

    core.oauth_cancel().unwrap();
    assert_eq!(done(second).await, Ok(None));
    assert!(!core.github_token_status(active(&core)));
    assert!(events.0.lock().unwrap().is_empty(), "there was no code to show");
}

#[tokio::test]
async fn a_token_is_stored_although_nobody_waits_any_more() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let id = add_profile(&core, "Left");
    core.switch_profile(id.clone()).unwrap();
    core.hosting_set_server(active(&core), "github".into(), address.clone()).unwrap();

    let caller = tokio::spawn({
        let core = core.clone();
        async move { core.github_connect(active(&core), Some(address), "the-token".into()).await }
    });
    let (_, connection) = request(&server).await;
    abandon(caller).await;
    answer(connection, r#"{ "login": "octocat" }"#).await;
    soon(async {
        while Vault::new(&id).token("github").is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_merge_is_sent_although_nobody_waits_any_more() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let id = add_profile(&core, "Merging");
    core.switch_profile(id.clone()).unwrap();
    core.hosting_set_server(active(&core), "github".into(), address.clone()).unwrap();
    Vault::new(&id).set_token("github", "the-token").unwrap();
    let repo = repo_at(&address);
    let status = core.integrations_status(active(&core), text(repo.path())).await.unwrap();
    let host = status.host.unwrap();

    let caller = tokio::spawn({
        let core = core.clone();
        async move { core.repo_pr_merge(host, 7, "squash".into(), Some("abc".into())).await }
    });
    let (head, _connection) = request(&server).await;
    abandon(caller).await;
    assert!(head.starts_with("PUT /api/v3/repos/o/r/pulls/7/merge "), "{head}");
}

/// Whatever is there would be merged, seen or not.
#[tokio::test]
async fn nothing_is_merged_without_a_commit_that_was_seen() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let id = add_profile(&core, "Merging");
    core.switch_profile(id.clone()).unwrap();
    core.hosting_set_server(active(&core), "github".into(), address.clone()).unwrap();
    Vault::new(&id).set_token("github", "the-token").unwrap();
    let repo = repo_at(&address);
    let host = core.integrations_status(active(&core), text(repo.path())).await.unwrap().host.unwrap();
    for unknown in [None, Some(String::new())] {
        let merge = core.repo_pr_merge(host.clone(), 7, "merge".into(), unknown);
        let merged = tokio::time::timeout(Duration::from_secs(5), merge).await.expect("it asked the host");
        assert_eq!(merged, Err(UNKNOWN_COMMITS.to_owned()));
    }
    drop(server);
}

/// The interfaces know this one by its words.
#[tokio::test]
async fn new_commits_are_told_in_their_own_words() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let id = add_profile(&core, "Merging");
    core.switch_profile(id.clone()).unwrap();
    core.hosting_set_server(active(&core), "github".into(), address.clone()).unwrap();
    Vault::new(&id).set_token("github", "the-token").unwrap();
    let repo = repo_at(&address);
    let status = core.integrations_status(active(&core), text(repo.path())).await.unwrap();
    let merge = core.repo_pr_merge(status.host.unwrap(), 7, "merge".into(), Some("abc".into()));
    let answer = async {
        let (head, mut connection) = request(&server).await;
        assert!(head.starts_with("PUT /api/v3/repos/o/r/pulls/7/merge "), "{head}");
        let answer = b"HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
        connection.write_all(answer).await.unwrap();
    };
    let (merged, ()) = tokio::join!(merge, answer);
    assert_eq!(merged, Err(NEW_COMMITS.to_owned()));
}

#[tokio::test]
async fn only_cancel_ends_a_sign_in() {
    let (_turn, core, _) = fresh().await;
    let server = github().await;
    core.oauth_set_client_id(active(&core), "github".into(), "client".into()).unwrap();
    let caller = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login(active(&core), "github".into()).await }
    });
    let (_, mut connection) = request(&server).await;
    abandon(caller).await;
    let ended = tokio::time::timeout(Duration::from_millis(100), connection.read_u8()).await;
    assert!(ended.is_err(), "the sign-in ended with its caller");
    core.oauth_cancel().unwrap();
    assert!(soon(connection.read_u8()).await.is_err(), "it goes on after Cancel");
}

#[tokio::test]
async fn gitlab_is_signed_in_at_with_the_browser() {
    let (_turn, core, events) = fresh().await;
    let (server, address) = listen().await;
    let gitlab = GitLabAddresses {
        authorize: format!("{address}/authorize"),
        token: format!("{address}/token"),
        api: address.clone(),
    };
    set_addresses(Addresses { gitlab, ..Addresses::default() });
    core.oauth_set_client_id(active(&core), "gitlab".into(), "client".into()).unwrap();
    let sign_in = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login(active(&core), "gitlab".into()).await }
    });
    // What the browser does, which a test does not open.
    let page = soon(async {
        loop {
            let url = events.0.lock().unwrap().iter().find_map(|event| match event {
                Event::SignIn { url, .. } => Some(url.clone()),
                _ => None,
            });
            match url {
                Some(url) => break url,
                None => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    })
    .await;
    assert!(page.starts_with(&format!("{address}/authorize?")), "{page}");
    let state = page.split('&').find_map(|part| part.strip_prefix("state=")).unwrap();
    let back = format!("GET {OAUTH_CALLBACK_PATH}?code=the-code&state={state} HTTP/1.1\r\n\r\n");
    let mut browser = soon(async {
        loop {
            match TcpStream::connect(("127.0.0.1", OAUTH_CALLBACK_PORT)).await {
                Ok(connection) => break connection,
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    })
    .await;
    browser.write_all(back.as_bytes()).await.unwrap();

    let (asks, connection) = request(&server).await;
    assert!(asks.starts_with("POST /token ") && asks.contains("code=the-code"), "{asks}");
    answer(connection, r#"{ "access_token": "the-token" }"#).await;
    let (asks, connection) = request(&server).await;
    assert!(asks.starts_with("GET /user "), "{asks}");
    answer(connection, r#"{ "username": "me" }"#).await;
    assert_eq!(done(sign_in).await, Ok(Some("me".into())));
    assert!(core.gitlab_token_status(active(&core)));
}

type Task = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// A command, and what its request has to begin with.
type Write = (&'static str, &'static str, Box<dyn Fn(Core) -> Task>);

fn write<F, T>(
    name: &'static str,
    request: &'static str,
    run: impl Fn(Core) -> F + Clone + Send + 'static,
) -> Write
where
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let task = move |core: Core| -> Task {
        let run = run.clone();
        Box::pin(async move { run(core).await.map(drop) })
    };
    (name, request, Box::new(task))
}

/// Everything that changes something at a server or signs in to one, asked for
/// by `profile` while it is connected to `server` with everything.
async fn writes(core: &Core, profile: &ProfileId, repo: &str, server: &str) -> Vec<Write> {
    let status = core.integrations_status(profile.clone(), repo.into()).await.unwrap();
    let host = status.host.unwrap();
    let jira = core.jira_status(profile.clone()).unwrap().account.unwrap();
    let trello = core.trello_status(profile.clone()).unwrap().account.unwrap();
    macro_rules! write {
        ($name:ident, $request:literal, $of:ident $(, $arg:expr)*) => {{
            let of = $of.clone();
            let site = server.to_owned();
            write(stringify!($name), $request, move |core| {
                let (of, _site) = (of.clone(), site.clone());
                async move { core.$name(of $(, $arg(&_site))*).await }
            })
        }};
    }
    let text = |text: &'static str| move |_: &str| text.to_owned();
    let seven = |_: &str| 7;
    let head = |_: &str| Some("abc".to_owned());
    let target = |_: &str| RepoRef::new("o", "r");
    vec![
        write!(repo_pr_comment, "POST /api/v3/repos/o/r/issues/7/comments ", host, seven, text("Hello")),
        write!(
            repo_pr_review,
            "POST /api/v3/repos/o/r/pulls/7/reviews ",
            host,
            seven,
            text("approve"),
            text("Fine"),
            head
        ),
        write!(repo_pr_merge, "PUT /api/v3/repos/o/r/pulls/7/merge ", host, seven, text("squash"), head),
        write!(repo_issue_comment, "POST /api/v3/repos/o/r/issues/7/comments ", host, seven, text("Hello")),
        write!(
            create_pull,
            "POST /api/v3/repos/o/r/pulls ",
            host,
            target,
            text("topic"),
            text("main"),
            text("Title"),
            text("Body"),
            |_: &str| false
        ),
        write!(jira_transition, "POST /rest/api/2/issue/GG-7/transitions ", jira, text("GG-7"), text("31")),
        write!(jira_add_comment, "POST /rest/api/2/issue/GG-7/comment ", jira, text("GG-7"), text("Hello")),
        write!(trello_move, "PUT /cards/c7?", trello, text("c7"), text("done")),
        write!(trello_add_comment, "POST /cards/c7/actions/comments?", trello, text("c7"), text("Hello")),
        write!(
            github_connect,
            "GET /api/v3/user ",
            profile,
            |site: &str| Some(site.to_owned()),
            text("another-token")
        ),
        write!(
            jira_connect,
            "GET /rest/api/2/myself ",
            profile,
            str::to_owned,
            text(""),
            text("another-token")
        ),
        write!(trello_connect, "GET /members/me?", profile, text("key"), text("another-token")),
        write!(oauth_login, "POST /code ", profile, text("github")),
    ]
}

/// Connected to everything at `address`, each token with the name of `profile`.
fn connected_to_all(core: &Core, profile: &ProfileId, address: &str) {
    let vault = Vault::new(profile.as_str());
    for provider in ["github", "jira", "trello"] {
        vault.set_token(provider, &format!("token-of-{}", profile.as_str())).unwrap();
    }
    core.update_settings(profile.as_str(), |settings| {
        settings.hosting.github_base_url = Some(address.into());
        settings.jira.site_url = Some(address.into());
        settings.trello.api_key = Some("key".into());
        settings.oauth.github_client_id = Some(format!("client-of-{}", profile.as_str()));
    })
    .unwrap();
}

/// Two profiles with accounts of their own at the same server, the first one
/// active, and a repository there.
async fn two_accounts() -> (MutexGuard<'static, ()>, Core, TcpListener, [ProfileId; 2], TempDir, String) {
    let (turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let github = GitHubAddresses {
        device_code: format!("{address}/code"),
        token: format!("{address}/token"),
        api: address.clone(),
    };
    set_addresses(Addresses { github, trello: address.clone(), ..Addresses::default() });
    let profiles = [active(&core), add_profile(&core, "Another").into()];
    profiles.iter().for_each(|profile| connected_to_all(&core, profile, &address));
    let repo = repo_at(&address);
    (turn, core, server, profiles, repo, address)
}

/// Goes on until it waits for something.
async fn begun<T>(task: &mut (impl Future<Output = T> + Unpin)) {
    std::future::poll_fn(|cx| {
        assert!(Pin::new(&mut *task).poll(cx).is_pending());
        Poll::Ready(())
    })
    .await
}

/// Nobody has asked, and nobody is about to.
async fn is_silent(server: &TcpListener) {
    let asked = tokio::time::timeout(Duration::from_millis(100), server.accept()).await;
    assert!(asked.is_err(), "something was sent");
}

#[tokio::test]
async fn what_is_sent_goes_out_with_the_account_the_user_saw() {
    let (_turn, core, server, [seen, other], repo, address) = two_accounts().await;
    for (name, begins, run) in writes(&core, &seen, &text(repo.path()), &address).await {
        // Another profile is chosen as soon as the button was pressed.
        core.switch_profile(seen.as_str().into()).unwrap();
        if name == "oauth_login" {
            // It is only for github.com.
            core.update_settings(seen.as_str(), |s| s.hosting.github_base_url = None).unwrap();
        }
        let mut sent = run(core.clone());
        begun(&mut sent).await;
        core.switch_profile(other.as_str().into()).unwrap();
        let sent = tokio::spawn(sent);
        let (asked, connection) = request(&server).await;
        assert!(asked.starts_with(begins), "{name}: {asked}");
        assert!(!asked.contains(&format!("-of-{}", other.as_str())), "{name}: {asked}");
        let is_new = name.ends_with("_connect");
        let of = if is_new { "another-token".into() } else { format!("-of-{}", seen.as_str()) };
        assert!(asked.contains(&of), "{name}: {asked}");
        drop(connection);
        assert!(done(sent).await.is_err(), "{name}: the server gave no answer");
    }
}

/// Cut off, nobody would know whether it arrived.
#[tokio::test]
async fn gitgud_stays_while_something_is_on_its_way() {
    let (_turn, core, server, [profile, _], repo, address) = two_accounts().await;
    let writes = writes(&core, &profile, &text(repo.path()), &address).await;
    let is_sent = |name: &str| !name.ends_with("_connect") && name != "oauth_login";
    let mut sent = 0;
    for (name, begins, run) in writes.into_iter().filter(|(name, ..)| is_sent(name)) {
        assert_eq!(core.busy(), []);
        let sending = tokio::spawn(run(core.clone()));
        let (asked, connection) = request(&server).await;
        assert!(asked.starts_with(begins), "{name}: {asked}");
        let kinds: Vec<_> = core.busy().into_iter().map(|running| running.kind).collect();
        assert_eq!(kinds, [RunningKind::Request], "{name}");
        let switching = tokio::task::spawn_blocking({
            let core = core.clone();
            move || switch(&core, Interface::Native, &Nobody)
        });
        assert_eq!(done(switching).await, Err(Refused::Request.into()), "{name}");
        drop(connection);
        assert!(done(sending).await.is_err(), "{name}: the server gave no answer");
        sent += 1;
    }
    assert_eq!(sent, 9);
}

struct Nobody;

impl Leaving for Nobody {
    fn hold(&self) {
        panic!("nothing may happen");
    }

    fn leave(&self) {}

    fn go_on(&self) {}
}

#[tokio::test]
async fn nothing_is_sent_once_another_profile_is_active() {
    let (_turn, core, server, [seen, other], repo, address) = two_accounts().await;
    let writes = writes(&core, &seen, &text(repo.path()), &address).await;
    // The window still shows the first one, and all buttons are there.
    core.switch_profile(other.as_str().into()).unwrap();
    for (name, _, run) in &writes {
        assert_eq!(soon(run(core.clone())).await, Err(OTHER_PROFILE.into()), "{name}");
    }
    let of = || seen.clone();
    for (name, done) in [
        ("github_disconnect", core.github_disconnect(of())),
        ("jira_disconnect", core.jira_disconnect(of())),
        ("trello_disconnect", core.trello_disconnect(of())),
        ("hosting_set_server", core.hosting_set_server(of(), "github".into(), "".into())),
        ("oauth_set_client_id", core.oauth_set_client_id(of(), "github".into(), "".into())),
        ("ai_set_active", core.ai_set_active(of(), Some("one".into())).map(drop)),
        ("ai_delete_provider", core.ai_delete_provider(of(), "one".into()).map(drop)),
        (
            "ai_save_provider",
            core.ai_save_provider(of(), "one".into(), address.clone(), vec![], None, Some("key".into()))
                .map(drop),
        ),
        ("forget_credential", core.forget_credential(of(), "pw".into(), address.clone())),
        (
            "set_ui_settings",
            core.set_ui_settings(of(), UiSettings::default(), UiSettings::default()).map(drop),
        ),
    ] {
        assert_eq!(done, Err(OTHER_PROFILE.into()), "{name}");
    }
    is_silent(&server).await;
    for profile in [&seen, &other] {
        let vault = Vault::new(profile.as_str());
        let token = format!("token-of-{}", profile.as_str());
        for provider in ["github", "jira", "trello"] {
            assert_eq!(vault.token(provider).as_ref(), Some(&token));
        }
        assert_eq!(vault.ai_key("one"), None);
        let saved = Settings::load_profile(profile.as_str()).unwrap();
        assert_eq!(saved.hosting.github_base_url.as_ref(), Some(&address));
        assert_eq!(saved.jira.site_url.as_ref(), Some(&address));
        assert_eq!((saved.trello.api_key.as_deref(), saved.ai.providers.len()), (Some("key"), 0));
    }

    // Back in the first one it is the same account again.
    core.switch_profile(seen.as_str().into()).unwrap();
    let (_, begins, run) = &writes[0];
    let sent = tokio::spawn(run(core.clone()));
    let (asked, _connection) = request(&server).await;
    assert!(asked.starts_with(begins) && asked.contains(&format!("token-of-{}", seen.as_str())), "{asked}");
    sent.abort();
}

#[tokio::test]
async fn nothing_is_sent_with_an_account_that_is_no_longer_the_one_shown() {
    let (_turn, core, server, [seen, _], repo, address) = two_accounts().await;
    let writes = writes(&core, &seen, &text(repo.path()), &address).await;
    // The rest are for signing in anew.
    let with_account = || writes.iter().take(9);
    let vault = Vault::new(seen.as_str());
    let server_of = |url: String| {
        core.update_settings(seen.as_str(), |settings| {
            settings.hosting.github_base_url = Some(url.clone());
            settings.jira.site_url = Some(url);
            settings.trello.api_key = Some("other key".into());
        })
        .unwrap();
    };
    let connected = || connected_to_all(&core, &seen, &address);
    let tokens = |change: &dyn Fn(&str)| ["github", "jira", "trello"].into_iter().for_each(change);
    type Change<'a> = (&'a str, Box<dyn Fn() + 'a>);
    let changes: [Change; 3] = [
        ("replaced", Box::new(|| tokens(&|one| vault.set_token(one, "somebody else").unwrap()))),
        ("disconnected", Box::new(|| tokens(&|one| vault.delete_token(one).unwrap()))),
        ("elsewhere", Box::new(|| server_of(format!("{address}/elsewhere")))),
    ];
    for (what, change) in changes {
        connected();
        change();
        for (name, _, run) in with_account() {
            assert_eq!(soon(run(core.clone())).await, Err(OTHER_ACCOUNT.into()), "{name}, {what}");
        }
    }
    // A login of one tracker opens no other one.
    connected();
    let jira = core.jira_status(seen.clone()).unwrap().account.unwrap();
    assert_eq!(jira.site(), Some(address.as_str()));
    let mut other = serde_json::to_value(&jira).unwrap();
    other["tracker"] = "trello".into();
    let other = serde_json::from_value(other).unwrap();
    let sent = soon(core.jira_add_comment(other, "GG-7".into(), "Hello".into())).await;
    assert_eq!(sent.err().as_deref(), Some(OTHER_ACCOUNT));
    is_silent(&server).await;
}

#[tokio::test]
async fn nothing_is_sent_for_a_profile_that_was_deleted() {
    let (_turn, core, server, [home, gone], repo, address) = two_accounts().await;
    core.switch_profile(gone.as_str().into()).unwrap();
    let writes = writes(&core, &gone, &text(repo.path()), &address).await;
    core.switch_profile(home.as_str().into()).unwrap();
    core.delete_profile(gone.as_str().into()).unwrap();
    for (name, _, run) in &writes {
        assert!(soon(run(core.clone())).await.is_err(), "{name}");
    }
    is_silent(&server).await;
}

/// What is shown and what is done with it have to be of the same account, and
/// `origin` can be another repository by then.
#[tokio::test]
async fn an_answer_is_all_of_one_profile() {
    let (_turn, core, server, [seen, other], repo, address) = two_accounts().await;
    core.update_settings(other.as_str(), |settings| settings.hosting.github_base_url = None).unwrap();
    let path = text(repo.path());

    let mut status = Box::pin(core.integrations_status(seen.clone(), path.clone()));
    begun(&mut status).await; // Git is asked for the address
    core.switch_profile(other.as_str().into()).unwrap();
    let status = soon(status).await.unwrap();
    assert_eq!(status.server.as_ref(), Some(&address));
    let host = status.host.unwrap();
    assert_eq!((host.profile(), host.repo()), (&seen, &RepoRef::new("o", "r")));
    assert!(!serde_json::to_string(&host).unwrap().contains("token"), "it is given to the web page");

    // What only reads does not mix either, and says no as well.
    let refused = Err::<(), String>(OTHER_PROFILE.into());
    assert_eq!(core.repo_pulls(host.clone(), "open".into(), None).await.map(drop), refused);
    assert_eq!(core.repo_pr(host.clone(), 7).await.map(drop), refused);
    assert_eq!(core.integrations_status(seen.clone(), path.clone()).await.map(drop), refused);
    assert_eq!(
        core.focus_prs(seen.clone(), vec![path.clone()], "open".into(), None).await.map(drop),
        refused
    );
    assert_eq!(core.list_account_repos(seen.clone(), "github".into()).await.map(drop), refused);
    assert_eq!(core.jira_status(seen.clone()).map(drop), refused);
    assert_eq!(core.ai_get_config(seen.clone()).map(drop), refused);
    let explain = core.ai_explain_changes(seen.clone(), path.clone(), "unstaged".into());
    assert_eq!(explain.await.map(drop), refused);
    let mut targets = Box::pin(core.pull_targets(other.clone(), path.clone(), "origin".into()));
    begun(&mut targets).await;
    core.switch_profile(seen.as_str().into()).unwrap();
    assert!(soon(targets).await.unwrap().is_none(), "the other one does not know this server");
    is_silent(&server).await;

    git(repo.path(), &["remote", "set-url", "origin", &format!("{address}/somebody/else.git")]);
    let sent = tokio::spawn({
        let core = core.clone();
        async move { core.repo_pr_comment(host, 7, "Hello".into()).await }
    });
    let (asked, _connection) = request(&server).await;
    assert!(asked.starts_with("POST /api/v3/repos/o/r/issues/7/comments "), "{asked}");
    sent.abort();
}

type OnRepository = (&'static str, Box<dyn FnOnce(Core, String) -> Task>);

fn of<T, F>(name: &'static str, run: impl FnOnce(Core, String) -> F + Send + 'static) -> OnRepository
where
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    (name, Box::new(|core, path| Box::pin(async { run(core, path).await.map(drop) })))
}

/// Git asks for a password by the id of its command, which begins with the
/// profile, and writes commits under its name.
#[tokio::test]
async fn git_keeps_the_logins_of_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let tmp = TempDir::new().unwrap();
    let repo = common::init_repo(&tmp);
    git(tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&repo, &["remote", "add", "origin", "../origin.git"]);
    git(&repo, &["push", "-q", "-u", "origin", "main"]);
    git(&repo, &["push", "-q", "origin", "main:refs/heads/old"]);
    git(&repo, &["tag", "v1"]);
    std::fs::write(repo.join("src/a.txt"), "later").unwrap();
    git(&repo, &["commit", "-q", "-am", "c2"]);
    // Whoever talks to the remote says whose command it is.
    let hooks = tmp.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    let note = "echo ${GUD_COMMAND_ID%/*} >> ../log";
    std::fs::write(hooks.join("pre-push"), format!("#!/bin/sh\n{note}\n")).unwrap();
    git(&repo, &["config", "core.hooksPath", &hooks.to_string_lossy()]);
    git(&repo, &["config", "remote.origin.uploadpack", &format!("{note}; git-upload-pack")]);
    let path = text(&repo);
    let (asked, other) = (active(&core), add_profile(&core, "Chosen while it waits"));

    let commands = [
        of("fetch", |core, path| async move { core.fetch_remote(path, None).await }),
        of("pull", |core, path| async move { core.pull_repo(path).await }),
        of("push", |core, path| async move { core.push_repo(path, None, None, None).await }),
        of("push to", |core, path| async move {
            core.repo_push_head_to(path, "origin".into(), "new".into()).await
        }),
        of("push tags", |core, path| async move { core.repo_push_tags(path, None).await }),
        of("delete", |core, path| async move {
            core.delete_remote_branch(path, "origin".into(), "old".into()).await
        }),
    ];
    for (name, run) in commands {
        core.switch_profile(asked.as_str().into()).unwrap();
        // A fetch in the background, say.
        let turn = core.remote_turn(&path).await;
        let mut command = run(core.clone(), path.clone());
        begun(&mut command).await;
        core.switch_profile(other.clone()).unwrap();
        drop(turn);
        soon(command).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        let log = tmp.path().join("log");
        until(name, || log.exists()).await;
        let whose = std::fs::read_to_string(&log).unwrap();
        assert!(whose.lines().all(|one| one == asked.as_str()), "{name}: {whose}");
        std::fs::remove_file(&log).unwrap();
    }
}

/// Profiles that write under a name of their own; the first is the active one.
fn two_names(core: &Core) -> [ProfileId; 2] {
    let ids = ["Ada", "Bob"].map(|name| {
        let git_email = format!("{name}@example.test");
        let draft =
            ProfileDraft { name: name.into(), color: "blue".into(), git_name: name.into(), git_email };
        core.create_profile(draft).unwrap().profiles.pop().unwrap().id
    });
    core.switch_profile(ids[0].clone()).unwrap();
    ids.map(ProfileId::from)
}

/// What Git says, in one line.
fn says(repo: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(args).current_dir(repo).output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A command, and how to see under whose name it wrote.
type Writing = (OnRepository, &'static [&'static str]);

fn yes(run: RemoteOpOutput) -> Result<(), String> {
    match run.code {
        Some(0) => Ok(()),
        _ => Err(run.stderr),
    }
}

async fn give_up(core: Core, path: String, kind: StoppedKind) -> Result<(), String> {
    let ended = core.repo_stopped_abort(path, kind, None).await?;
    match ended.code {
        Some(0) => Ok(()),
        _ => Err(ended.stderr),
    }
}

/// Everything that writes a commit or a tag, for a repository made for it.
fn writing() -> Vec<Writing> {
    const LAST: &[&str] = &["log", "-1", "--format=%cn"];
    vec![
        (of("commit", |core, path| core.commit(path, "c".into(), Some(true), None, None, None)), LAST),
        (
            of("tag", |core, path| async move {
                core.repo_tag_create(path, "v1".into(), None, Some("m".into()), false).await.and_then(yes)
            }),
            &["for-each-ref", "--format=%(taggername)", "refs/tags/v1"],
        ),
        (
            of("revert", |core, path| async move {
                core.repo_revert(path, "main".into(), None).await.and_then(yes)
            }),
            LAST,
        ),
        (
            of("merge", |core, path| async move {
                core.repo_merge(path, "topic".into(), None).await.and_then(yes)
            }),
            LAST,
        ),
        (
            of("cherry-pick", |core, path| async move {
                core.repo_cherry_pick(path, vec!["topic".into()]).await.and_then(yes)
            }),
            LAST,
        ),
        (
            of("rebase", |core, path| async move {
                core.repo_rebase_onto(path, "topic".into()).await.and_then(yes)
            }),
            LAST,
        ),
        (
            of("stash", |core, path| async move {
                std::fs::write(std::path::Path::new(&path).join("src/a.txt"), "changed").unwrap();
                core.repo_stash_push(path, None, false).await.and_then(yes)
            }),
            &["log", "-1", "--format=%cn", "stash"],
        ),
    ]
}

/// `main` and `topic` have a commit each that the other one does not have.
fn forked(tmp: &TempDir) -> std::path::PathBuf {
    let repo = common::init_repo(tmp);
    git(&repo, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(repo.join("topic.txt"), "t").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "topic"]);
    git(&repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join("main.txt"), "m").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "main"]);
    repo
}

/// Pressed, and then another profile is chosen before Git begins.
#[tokio::test]
async fn git_writes_under_the_name_of_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let [ada, bob] = two_names(&core);
    for ((name, run), whose) in writing() {
        let tmp = TempDir::new().unwrap();
        let repo = forked(&tmp);
        core.switch_profile(ada.as_str().into()).unwrap();
        let command = core.run(|core| run(core, text(&repo)));
        core.switch_profile(bob.as_str().into()).unwrap();
        soon(command).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(says(&repo, whose), "Ada", "{name}");
    }
    // The other one is there by now.
    for ((name, run), whose) in writing() {
        let tmp = TempDir::new().unwrap();
        let repo = forked(&tmp);
        soon(run(core.of(Some(&ada)).unwrap(), text(&repo))).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(says(&repo, whose), "Ada", "{name}");
    }
    core.delete_profile(ada.as_str().into()).unwrap();
    assert_eq!(core.of(Some(&ada)).err().as_deref(), Some(OTHER_PROFILE));
}

/// Its command waits while the profile goes, and one with its name comes.
#[tokio::test]
async fn a_command_of_a_deleted_profile_is_not_one_of_the_next() {
    let (_turn, core, _) = fresh().await;
    let [ada, bob] = two_names(&core);
    let tmp = TempDir::new().unwrap();
    let repo = forked(&tmp);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let busy = core.run_ordered(move |_| wait.recv().map_err(|e| e.to_string()));
    let path = text(&repo);
    let tag = core.run(|core| async move {
        core.repo_tag_create(path, "v1".into(), None, Some("m".into()), false).await.and_then(yes)
    });
    core.switch_profile(bob.as_str().into()).unwrap();
    core.delete_profile(ada.as_str().into()).unwrap();
    let draft = ProfileDraft { name: "Ada".into(), git_name: "Stranger".into(), ..Default::default() };
    let next = core.create_profile(draft).unwrap().profiles.pop().unwrap().id;
    assert_ne!(next, ada.as_str());
    core.switch_profile(next).unwrap();
    go.send(()).unwrap();
    soon(busy).await.unwrap();
    soon(tag).await.unwrap();
    assert_eq!(says(&repo, &["for-each-ref", "--format=%(taggername)", "refs/tags/v1"]), "Ada");
}

/// Everything that writes files out, and what has to happen to `src/a.txt`
/// before. A filter such as that of Git LFS downloads them, with a login.
fn writing_out(tmp: &TempDir) -> Vec<(OnRepository, &'static [&'static [&'static str]])> {
    let patch = text(&tmp.path().join("a.patch"));
    let copy = text(&tmp.path().join("copy"));
    const STASH: &[&[&str]] = &[&["checkout", "-q", "topic", "--", "src/a.txt"], &["stash", "-q"]];
    vec![
        (of("checkout", |core, path| async move { core.checkout_branch(path, "topic".into()).await }), &[]),
        (
            of(
                "reset",
                |core, path| async move { core.repo_reset(path, "topic".into(), "hard".into()).await },
            ),
            &[],
        ),
        (
            of("worktree", |core, path| async move {
                core.repo_worktree_add(path, copy, None, Some("topic".into()), true).await.and_then(yes)
            }),
            &[],
        ),
        (
            of("apply a stash", |core, path| async move {
                core.repo_stash_apply(path, "stash@{0}".into()).await.and_then(yes)
            }),
            STASH,
        ),
        (
            of("pop a stash", |core, path| async move {
                core.repo_stash_pop(path, "stash@{0}".into()).await.and_then(yes)
            }),
            STASH,
        ),
        (
            of(
                "give up a rebase",
                |core, path| async move { give_up(core, path, StoppedKind::Rebase).await },
            ),
            &[&["rebase", "topic"]],
        ),
        (
            of("give up a cherry-pick", |core, path| async move {
                give_up(core, path, StoppedKind::CherryPick).await
            }),
            &[&["cherry-pick", "topic"]],
        ),
        (
            of("discard", |core, path| async move {
                core.discard_files(path, vec!["src/a.txt".into()], vec![]).await
            }),
            &[&["checkout", "-q", "topic", "--", "src/a.txt"], &["reset", "-q"]],
        ),
        (of("patch", |core, path| async move { core.apply_patch(path, patch).await.and_then(yes) }), &[]),
        (
            of("conflict", |core, path| async move {
                core.repo_resolve_conflict(path, "src/a.txt".into(), "theirs".into(), None, None).await
            }),
            &[&["merge", "topic"]],
        ),
    ]
}

#[tokio::test]
async fn git_writes_files_with_the_logins_of_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let [ada, bob] = two_names(&core);
    let count = writing_out(&TempDir::new().unwrap()).len();
    for number in 0..count {
        let tmp = TempDir::new().unwrap();
        let repo = common::init_repo(&tmp);
        for (branch, content) in [("topic", "theirs\n"), ("main", "ours\n")] {
            git(&repo, &["checkout", "-q", "-B", branch, "main"]);
            std::fs::write(repo.join("src/a.txt"), content).unwrap();
            git(&repo, &["commit", "-q", "-am", branch]);
            git(&repo, &["branch", "-q", "-f", &format!("{branch}-is"), branch]);
            if branch == "topic" {
                git(&repo, &["checkout", "-q", "main"]);
            }
        }
        let patch = says(&repo, &["diff", "main", "topic"]);
        std::fs::write(tmp.path().join("a.patch"), patch + "\n").unwrap();
        let ((name, run), before) = writing_out(&tmp).swap_remove(number);
        for args in before {
            // Some of them stop at a conflict, which is what they are for.
            let _ = std::process::Command::new("git").args(*args).current_dir(&repo).output().unwrap();
        }
        let log = tmp.path().join("log");
        let filter = format!("echo ${{GUD_COMMAND_ID%/*}} >> '{}'; cat", text(&log).replace('\\', "/"));
        std::fs::write(repo.join(".git/info/attributes"), "*.txt filter=who\n").unwrap();
        git(&repo, &["config", "filter.who.smudge", &filter]);

        core.switch_profile(ada.as_str().into()).unwrap();
        let command = core.run(|core| run(core, text(&repo)));
        core.switch_profile(bob.as_str().into()).unwrap();
        soon(command).await.unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut whose: Vec<String> =
            std::fs::read_to_string(&log).unwrap_or_default().lines().map(Into::into).collect();
        whose.dedup();
        assert_eq!(whose, [ada.as_str()], "{name}");
    }
}

/// The name can be changed at any time, and counts from then on.
#[tokio::test]
async fn a_new_name_counts_for_what_is_asked_after_it() {
    let (_turn, core, _) = fresh().await;
    let [ada, _] = two_names(&core);
    let tmp = TempDir::new().unwrap();
    let repo = forked(&tmp);
    let draft = ProfileDraft {
        name: "Ada".into(),
        color: "blue".into(),
        git_name: "Ada L".into(),
        git_email: "ada@example.test".into(),
    };
    let id = ada.as_str().to_owned();
    let saved = core.run_ordered(move |core| core.update_profile(id, draft));
    let path = text(&repo);
    let tag = core.run(|core| async move {
        core.repo_tag_create(path, "v1".into(), None, Some("m".into()), false).await
    });
    soon(saved).await.unwrap();
    soon(tag).await.unwrap();
    assert_eq!(says(&repo, &["for-each-ref", "--format=%(taggername)"]).lines().last(), Some("Ada L"));
}

/// The logins, which Git asks for by the id of its command.
#[tokio::test]
async fn git_talks_to_a_remote_with_the_logins_of_the_profile_that_asked() {
    let (_turn, core, _) = fresh().await;
    let [ada, bob] = two_names(&core);
    let tmp = TempDir::new().unwrap();
    let repo = common::init_repo(&tmp);
    git(tmp.path(), &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(&repo, &["remote", "add", "origin", "../origin.git"]);
    git(&repo, &["push", "-q", "origin", "main"]);
    let note = "echo ${GUD_COMMAND_ID%/*} >> ../log";
    git(&repo, &["config", "remote.origin.uploadpack", &format!("{note}; git-upload-pack")]);
    let path = text(&repo);
    let log = || {
        let log = tmp.path().join("log");
        let said = std::fs::read_to_string(&log).unwrap();
        std::fs::remove_file(log).unwrap();
        said.trim().to_owned()
    };

    let fetch = |core: Core| {
        let path = path.clone();
        async move { core.fetch_remote(path, None).await }
    };
    let command = core.run(fetch);
    core.switch_profile(bob.as_str().into()).unwrap();
    soon(command).await.unwrap();
    assert_eq!(log(), ada.as_str());
    soon(fetch(core.of(Some(&ada)).unwrap())).await.unwrap();
    assert_eq!(log(), ada.as_str());
    soon(fetch(core.clone())).await.unwrap();
    assert_eq!(log(), bob.as_str());

    // A clone also notes where it went.
    core.switch_profile(ada.as_str().into()).unwrap();
    let (from, to) = (text(&tmp.path().join("origin.git")), text(tmp.path()));
    let command = core.run(|core| async move { core.clone_repo("1".into(), from, to, "copy".into()).await });
    core.switch_profile(bob.as_str().into()).unwrap();
    let copy = soon(command).await.unwrap();
    assert!(core.list_recent().unwrap().is_empty());
    core.switch_profile(ada.as_str().into()).unwrap();
    assert_eq!(core.list_recent().unwrap(), [copy]);
    // Its hooks come from here, and one says whose command it is. The switch
    // comes when it has begun, and Git has not.
    let template = tmp.path().join("template");
    std::fs::create_dir_all(template.join("hooks")).unwrap();
    let hook = format!("#!/bin/sh\necho ${{GUD_COMMAND_ID%/*}} > '{}'\n", text(&tmp.path().join("log")));
    std::fs::write(template.join("hooks/post-checkout"), hook.replace('\\', "/")).unwrap();
    std::env::set_var("GIT_TEMPLATE_DIR", &template);
    let (from, to) = (text(&tmp.path().join("origin.git")), text(tmp.path()));
    let mut command = Box::pin(core.clone_repo("2".into(), from, to, "again".into()));
    begun(&mut command).await;
    core.switch_profile(bob.as_str().into()).unwrap();
    let cloned = soon(command).await;
    std::env::remove_var("GIT_TEMPLATE_DIR");
    cloned.unwrap();
    assert_eq!(log(), ada.as_str());
}

/// The lists of a profile change only for whoever sees them.
#[tokio::test]
async fn the_lists_of_the_next_profile_stay_as_they_are() {
    let (_turn, core, _) = fresh().await;
    let [ada, bob] = two_names(&core);
    let tmp = TempDir::new().unwrap();
    let repo = text(&common::init_repo(&tmp));
    core.switch_profile(bob.as_str().into()).unwrap();
    for path in ["C:/one", "C:/two"] {
        core.add_favorite(path.into()).unwrap();
    }
    soon(core.open_repo(repo.clone(), None)).await.unwrap();
    let before = (core.list_favorites().unwrap(), core.list_recent().unwrap());

    type Change = fn(&Core, String) -> Result<(), String>;
    let changes: [(&str, Change); 4] = [
        ("add", |core, _| core.add_favorite("C:/three".into())),
        ("remove", |core, _| core.remove_favorite("C:/one".into())),
        ("order", |core, _| core.reorder_favorites(vec!["C:/three".into()])),
        ("forget", |core, repo| core.remove_recent(repo)),
    ];
    for (name, change) in changes {
        let of = core.of(Some(&ada)).unwrap();
        assert_eq!(change(&of, repo.clone()), Err(OTHER_PROFILE.into()), "{name}");
        // The one that shows is on its way out, and the next one not there yet.
        core.switch_profile(ada.as_str().into()).unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let busy = core.run_ordered(move |_| wait.recv().map_err(|e| e.to_string()));
        let to = bob.as_str().to_owned();
        let switched = core.run_ordered(move |core| core.switch_profile(to));
        let path = repo.clone();
        let changed = core.run_ordered(move |core| change(core, path));
        go.send(()).unwrap();
        soon(busy).await.unwrap();
        soon(switched).await.unwrap();
        assert_eq!(soon(changed).await, Err(OTHER_PROFILE.into()), "{name}");
    }
    let of = core.of(Some(&ada)).unwrap();
    assert_eq!(soon(of.open_repo(repo.clone(), None)).await.err().as_deref(), Some(OTHER_PROFILE));
    assert_eq!((core.list_favorites().unwrap(), core.list_recent().unwrap()), before);
}

/// Whatever a test forgets: no name is looked up and nothing leaves.
#[tokio::test]
async fn no_test_reaches_another_address() {
    let (_turn, core, _) = fresh().await;
    set_addresses(Addresses::default());
    let is_stopped = |what: &str, answer: Result<(), String>| {
        let error = answer.expect_err(what);
        assert!(!error.contains("dns"), "{what}: {error}");
    };
    is_stopped("avatar", soon(core.avatar("somebody@gitgud.invalid".into())).await.map(drop));
    is_stopped("picture", soon(core.picture("https://gitgud.invalid/a.png".into())).await.map(drop));
    is_stopped("github", soon(core.github_connect(active(&core), None, "t".into())).await.map(drop));
    is_stopped("gitlab", soon(core.gitlab_connect(active(&core), None, "t".into())).await.map(drop));
    is_stopped("bitbucket", soon(core.bitbucket_connect(active(&core), "t".into())).await.map(drop));
    is_stopped("codeberg", soon(core.codeberg_connect(active(&core), "t".into())).await.map(drop));
    is_stopped(
        "azure",
        soon(core.azure_connect(active(&core), "example".into(), "t".into())).await.map(drop),
    );
    is_stopped("trello", soon(core.trello_connect(active(&core), "k".into(), "t".into())).await.map(drop));
    let jira = core.jira_connect(active(&core), "https://gitgud.invalid".into(), "a@b".into(), "t".into());
    is_stopped("jira", soon(jira).await.map(drop));
    core.oauth_set_client_id(active(&core), "github".into(), "client".into()).unwrap();
    is_stopped("sign-in", soon(core.oauth_login(active(&core), "github".into())).await.map(drop));
}

// ---- a secret and the settings that go with it ----

/// Makes the settings file impossible to replace, as a program does that has it
/// open, until this is dropped.
#[cfg(windows)]
fn locked_settings() -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let file = common::config().join("settings.toml");
    std::fs::OpenOptions::new().read(true).share_mode(1).open(file).unwrap()
}

/// The secrets of a profile cannot be changed until this is dropped.
struct Stuck(String);

impl Stuck {
    fn new(profile: &ProfileId) -> Self {
        set_stuck(profile.as_str(), true);
        Self(profile.as_str().into())
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        set_stuck(&self.0, false);
    }
}

fn server_of(core: &Core) -> Option<String> {
    core.hosting_servers(active(core)).unwrap().github
}

#[cfg(windows)]
#[tokio::test]
async fn a_token_never_meets_a_server_it_was_not_made_for() {
    let (_turn, core, _) = fresh().await;
    let profile = active(&core);
    let vault = Vault::new(profile.as_str());
    let set = |url: &str| core.hosting_set_server(profile.clone(), "github".into(), url.into());
    set("https://old.invalid").unwrap();
    vault.set_token("github", "the-token").unwrap();

    // The settings cannot be saved: both stay.
    let locked = locked_settings();
    set("https://new.invalid").unwrap_err();
    drop(locked);
    assert_eq!(server_of(&core).as_deref(), Some("https://old.invalid"));
    assert_eq!(vault.token("github").as_deref(), Some("the-token"));

    // The token cannot be deleted: both stay.
    let stuck = Stuck::new(&profile);
    set("https://new.invalid").unwrap_err();
    drop(stuck);
    assert_eq!(server_of(&core).as_deref(), Some("https://old.invalid"));
    assert_eq!(vault.token("github").as_deref(), Some("the-token"));

    // The same server in other words is no change.
    for same in ["https://old.invalid/", "HTTPS://OLD.invalid", "https://old.invalid:443//"] {
        set(same).unwrap();
        assert_eq!(vault.token("github").as_deref(), Some("the-token"), "{same}");
        assert_eq!(server_of(&core).as_deref(), Some("https://old.invalid"), "{same}");
    }

    for other in ["https://old.invalid/git", "http://old.invalid", "https://old.invalid:444", ""] {
        vault.set_token("github", "the-token").unwrap();
        set(other).unwrap();
        assert_eq!(vault.token("github"), None, "{other}");
        set("https://old.invalid").unwrap();
    }
}

#[tokio::test]
async fn a_token_is_not_stored_when_its_server_was_changed_meanwhile() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let profile = active(&core);
    core.hosting_set_server(profile.clone(), "github".into(), address.clone()).unwrap();
    let connect = tokio::spawn({
        let (core, profile) = (core.clone(), profile.clone());
        async move { core.github_connect(profile, Some(address), "the-token".into()).await }
    });
    let (_, connection) = request(&server).await;
    core.hosting_set_server(profile.clone(), "github".into(), "https://new.invalid".into()).unwrap();
    answer(connection, r#"{ "login": "octocat" }"#).await;
    done(connect).await.unwrap_err();
    assert!(!core.github_token_status(profile));
}

/// The browser signs in at github.com only.
#[tokio::test]
async fn a_sign_in_does_not_count_for_a_server_of_ones_own() {
    let (_turn, core, _) = fresh().await;
    let server = github().await;
    let profile = active(&core);
    core.oauth_set_client_id(profile.clone(), "github".into(), "client".into()).unwrap();
    let sign_in = tokio::spawn({
        let (core, profile) = (core.clone(), profile.clone());
        async move { core.oauth_login(profile, "github".into()).await }
    });
    let (_, connection) = request(&server).await;
    answer(connection, r#"{ "device_code": "secret", "user_code": "A", "verification_uri": "https://github.invalid", "expires_in": 60, "interval": 0 }"#).await;
    let (_, connection) = request(&server).await;
    core.hosting_set_server(profile.clone(), "github".into(), "https://new.invalid".into()).unwrap();
    answer(connection, r#"{ "access_token": "the-token" }"#).await;
    let (_, connection) = request(&server).await;
    answer(connection, r#"{ "login": "octocat" }"#).await;
    done(sign_in).await.unwrap_err();
    assert!(!core.github_token_status(profile.clone()));
    // And none begins.
    soon(core.oauth_login(profile, "github".into())).await.unwrap_err();
}

#[tokio::test]
async fn disconnecting_says_what_is_true() {
    let (_turn, core, _) = fresh().await;
    let profile = active(&core);
    let vault = Vault::new(profile.as_str());
    let all = || {
        [
            core.github_disconnect(profile.clone()),
            core.gitlab_disconnect(profile.clone()),
            core.bitbucket_disconnect(profile.clone()),
            core.azure_disconnect(profile.clone()),
            core.codeberg_disconnect(profile.clone()),
            core.jira_disconnect(profile.clone()),
            core.trello_disconnect(profile.clone()),
        ]
    };
    // They are gone already, which is what was wanted.
    assert!(all().iter().all(|one| one.is_ok()), "{:?}", all());

    for provider in PROVIDERS {
        vault.set_token(provider, "the-token").unwrap();
    }
    core.update_settings(profile.as_str(), |s| {
        s.jira.site_url = Some("https://jira.invalid".into());
        s.trello.api_key = Some("key".into());
    })
    .unwrap();
    let stuck = Stuck::new(&profile);
    assert!(all().iter().all(|one| one.is_err()), "{:?}", all());
    drop(stuck);
    assert!(core.jira_status(profile.clone()).unwrap().account.is_some());
    assert!(core.trello_status(profile.clone()).unwrap().account.is_some());
    assert!(all().iter().all(|one| one.is_ok()));
    assert!(PROVIDERS.iter().all(|provider| vault.token(provider).is_none()));
}

#[cfg(windows)]
#[tokio::test]
async fn a_new_login_at_jira_is_stored_with_its_site_or_not_at_all() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let profile = active(&core);
    let vault = Vault::new(profile.as_str());
    vault.set_token("jira", "old-token").unwrap();
    core.update_settings(profile.as_str(), |s| s.jira.site_url = Some("https://old.invalid".into())).unwrap();
    let connect = |token: String| {
        let (core, profile, address) = (core.clone(), profile.clone(), address.clone());
        tokio::spawn(async move { core.jira_connect(profile, address, "".into(), token).await })
    };
    let is_as_before = || {
        assert_eq!(vault.token("jira").as_deref(), Some("old-token"));
        let site = core.jira_status(profile.clone()).unwrap().site_url;
        assert_eq!(site.as_deref(), Some("https://old.invalid"));
    };

    let task = connect("new-token".into());
    let (_, connection) = request(&server).await;
    let locked = locked_settings();
    answer(connection, r#"{ "name": "me" }"#).await;
    done(task).await.unwrap_err();
    drop(locked);
    is_as_before();

    // Windows does not take one as long as this.
    let task = connect("n".repeat(1300));
    let (_, connection) = request(&server).await;
    answer(connection, r#"{ "name": "me" }"#).await;
    done(task).await.unwrap_err();
    is_as_before();
}

const ALPHA: &str = "https://alpha.invalid/v1";
const BETA: &str = "https://beta.invalid/v1";

/// Saves a provider with one model. `key` as `ai_save_provider` has it.
fn save_ai(core: &Core, name: &str, url: &str, key: Option<&str>) -> Result<(), String> {
    let (url, key) = (url.to_string(), key.map(String::from));
    core.ai_save_provider(active(core), name.into(), url, vec!["m".into()], None, key).map(drop)
}

fn delete_ai(core: &Core, name: &str) -> Result<AiConfigView, String> {
    core.ai_delete_provider(active(core), name.into())
}

fn ai_url(core: &Core, name: &str) -> Option<String> {
    let config = core.ai_get_config(active(core)).unwrap();
    config.providers.into_iter().find(|one| one.name == name).map(|one| one.base_url)
}

#[cfg(windows)]
#[tokio::test]
async fn an_ai_provider_is_saved_with_its_key_or_not_at_all() {
    let (_turn, core, _) = fresh().await;
    let profile = active(&core);
    let vault = Vault::new(profile.as_str());
    let is_as_before = |what: &str| {
        assert_eq!(ai_url(&core, "one").as_deref(), Some(ALPHA), "{what}");
        assert_eq!(vault.ai_key("one").as_deref(), Some("alpha-key"), "{what}");
    };
    save_ai(&core, "one", ALPHA, Some("alpha-key")).unwrap();

    let locked = locked_settings();
    for key in [Some("beta-key"), Some("")] {
        save_ai(&core, "one", BETA, key).unwrap_err();
        is_as_before("the settings cannot be saved");
    }
    assert!(delete_ai(&core, "one").is_err());
    is_as_before("the settings cannot be saved");
    drop(locked);

    let stuck = Stuck::new(&profile);
    for key in [Some("beta-key"), Some("")] {
        save_ai(&core, "one", BETA, key).unwrap_err();
        is_as_before("the key cannot be changed");
    }
    assert!(delete_ai(&core, "one").is_err());
    is_as_before("the key cannot be changed");
    drop(stuck);

    // Windows takes the old one away, and refuses the new one.
    save_ai(&core, "one", BETA, Some(&"k".repeat(1300))).unwrap_err();
    is_as_before("the key is too long");

    delete_ai(&core, "one").unwrap();
    assert_eq!((ai_url(&core, "one"), vault.ai_key("one")), (None, None));
}

#[tokio::test]
async fn the_key_of_an_ai_provider_stays_with_its_server() {
    let (_turn, core, _) = fresh().await;
    let vault = Vault::new(active(&core).as_str());
    let key = || vault.ai_key("one");
    save_ai(&core, "one", ALPHA, Some("alpha-key")).unwrap();
    // Another place at the same server.
    save_ai(&core, "one", "https://ALPHA.invalid:443/v2/", None).unwrap();
    assert_eq!(key().as_deref(), Some("alpha-key"));

    for other in [BETA, "http://alpha.invalid/v1", "https://alpha.invalid:8443/v1"] {
        assert_eq!(
            save_ai(&core, "one", other, None).err().as_deref(),
            Some(KEY_FOR_OTHER_SERVER),
            "{other}"
        );
        assert_eq!(key().as_deref(), Some("alpha-key"));
    }
    save_ai(&core, "one", BETA, Some("beta-key")).unwrap();
    assert_eq!(key().as_deref(), Some("beta-key"));
    save_ai(&core, "one", ALPHA, Some("")).unwrap();
    assert_eq!(key(), None);
    save_ai(&core, "one", BETA, None).unwrap();

    // What was left behind by a provider that is gone is not for a new one.
    vault.set_ai_key("two", "of another two").unwrap();
    save_ai(&core, "two", BETA, None).unwrap();
    assert_eq!(vault.ai_key("two"), None);
}

/// Windows keeps one key for both.
#[tokio::test]
async fn names_of_ai_providers_differ_in_more_than_their_case() {
    let (_turn, core, _) = fresh().await;
    let profile = active(&core);
    let vault = Vault::new(profile.as_str());
    save_ai(&core, "OpenAI", ALPHA, Some("alpha-key")).unwrap();
    for twin in ["openai", "OPENAI", " openAI "] {
        for key in [None, Some("beta-key"), Some("")] {
            assert_eq!(save_ai(&core, twin, BETA, key).err().as_deref(), Some(AI_NAME_TAKEN), "{twin}");
        }
    }
    assert_eq!(vault.ai_key("OpenAI").as_deref(), Some("alpha-key"));

    // Two that are there already, from before this was refused.
    core.update_settings(profile.as_str(), |s| {
        let twin =
            ProviderConfig { name: "openai".into(), base_url: BETA.into(), ..s.ai.providers[0].clone() };
        s.ai.providers.push(twin);
    })
    .unwrap();
    let config = core.ai_set_active(profile.clone(), Some("openai".into())).unwrap();
    let shares: Vec<_> = config.providers.iter().map(|one| one.shares_key_with.as_deref()).collect();
    assert_eq!(shares, [Some("openai"), Some("OpenAI")]);
    // Nobody knows whose key it is, so it goes to neither.
    let tmp = TempDir::new().unwrap();
    let repo = common::init_repo(&tmp);
    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    let write = core.ai_generate_commit_message(profile.clone(), text(&repo), "all".into(), "".into());
    assert_eq!(soon(write).await, Err(AI_SHARED_KEY.into()));

    // One of them goes, and the key with it: it may have been the key of that one.
    let config = delete_ai(&core, "openai").unwrap();
    assert_eq!(config.providers.len(), 1);
    assert!(!config.providers[0].has_key && config.providers[0].shares_key_with.is_none());
    save_ai(&core, "OpenAI", ALPHA, Some("alpha-key")).unwrap();
}

#[tokio::test]
async fn an_address_with_a_password_is_refused() {
    let (_turn, core, _) = fresh().await;
    let profile = active(&core);
    for address in
        ["https://me:secret@git.invalid", "https://secret@git.invalid/x", "http://:secret@git.invalid"]
    {
        for provider in ["github", "gitlab"] {
            let refused = core.hosting_set_server(profile.clone(), provider.into(), address.into());
            assert_eq!(refused, Err(ADDRESS_WITH_LOGIN.into()), "{address}");
        }
        let refused = save_ai(&core, "one", address, Some("key")).err();
        assert_eq!(refused.as_deref(), Some(ADDRESS_WITH_LOGIN), "{address}");
        let connect = core.jira_connect(profile.clone(), address.into(), "me".into(), "token".into());
        assert_eq!(soon(connect).await, Err(ADDRESS_WITH_LOGIN.into()), "{address}");
    }
    let saved = std::fs::read_to_string(common::config().join("settings.toml")).unwrap_or_default();
    assert!(!saved.contains("secret"), "{saved}");
    assert_eq!(server_of(&core), None);
}

// ---- another program changes the same accounts ----

/// Another GitGud, or `gud`, with the same settings and secrets, and this one,
/// which knows what `before` did.
async fn two_programs(before: impl FnOnce(&Core)) -> (MutexGuard<'static, ()>, Core, Arc<Events>, Core) {
    let (turn, other, _) = fresh().await;
    before(&other);
    let (this, events) = common::core();
    (turn, this, events, other)
}

fn set_server(core: &Core, url: &str) -> Result<(), String> {
    core.hosting_set_server(active(core), "github".into(), url.into())
}

/// It was told once that there is something to read again.
async fn is_told(events: &Events) {
    until("the news", || {
        let mut events = events.0.lock().unwrap();
        let count = events.len();
        events.retain(|event| !matches!(event, Event::AccountsChanged));
        count - events.len() == 1
    })
    .await;
}

/// As a form does that was opened while `server` showed.
fn connect(core: &Core, server: &str, token: &str) -> JoinHandle<Result<String, String>> {
    let (core, profile) = (core.clone(), active(core));
    let (server, token) = (Some(server.to_string()), token.to_string());
    tokio::spawn(async move { core.github_connect(profile, server, token).await })
}

#[tokio::test]
async fn a_token_of_another_program_goes_to_no_server_it_was_not_made_for() {
    let (one, at_one) = listen().await;
    let (two, at_two) = listen().await;
    let (_turn, this, events, other) = two_programs(|other| set_server(other, &at_one).unwrap()).await;
    set_server(&other, &at_two).unwrap();
    let connected = connect(&other, &at_two, "of-two");
    answer(request(&two).await.1, r#"{ "login": "me" }"#).await;
    done(connected).await.unwrap();

    let profile = active(&this);
    let list = || this.list_account_repos(profile.clone(), "github".into());
    assert_eq!(soon(list()).await.err().as_deref(), Some(OTHER_ACCOUNT));
    is_told(&events).await;
    is_silent(&one).await;
    // What is shown is the new server, and that is where it goes.
    assert_eq!(server_of(&this), Some(at_two));
    let listed = tokio::spawn({
        let (this, profile) = (this.clone(), profile.clone());
        async move { this.list_account_repos(profile, "github".into()).await }
    });
    let (asked, connection) = request(&two).await;
    assert!(asked.contains("of-two"), "{asked}");
    answer(connection, "[]").await;
    done(listed).await.unwrap();
    is_silent(&one).await;
}

/// Without a server of one's own it would go to github.com.
#[tokio::test]
async fn the_token_of_ones_own_server_never_goes_to_github() {
    let (_turn, this, events, other) = two_programs(|_| ()).await;
    let server = github().await;
    let vault = Vault::new(active(&this).as_str());
    let repo = repo_at("https://github.com");
    let status = || this.integrations_status(active(&this), text(repo.path()));

    vault.set_token("github", "of-github").unwrap();
    let seen = status().await.unwrap().host.unwrap();
    set_server(&other, "https://own.invalid").unwrap();
    vault.set_token("github", "of-own").unwrap();
    let listed = this.list_account_repos(active(&this), "github".into());
    assert_eq!(soon(listed).await.err().as_deref(), Some(OTHER_ACCOUNT));
    is_told(&events).await;
    let sent = this.repo_pr_comment(seen, 1, "Hello".into());
    assert_eq!(soon(sent).await.err().as_deref(), Some(OTHER_ACCOUNT));
    // It is known by now, and is none at github.com.
    let status = status().await.unwrap();
    assert!(status.host.is_none() && !status.has_token);
    is_silent(&server).await;
}

#[tokio::test]
async fn a_token_is_only_stored_beside_the_server_it_was_checked_at() {
    let (one, at_one) = listen().await;
    let (two, at_two) = listen().await;
    let (_turn, this, events, other) = two_programs(|other| set_server(other, &at_one).unwrap()).await;
    let vault = Vault::new(active(&this).as_str());

    // The user types it for the server that shows, which is not the one in the file.
    set_server(&other, &at_two).unwrap();
    assert_eq!(done(connect(&this, &at_one, "of-one")).await, Err(OTHER_ACCOUNT.into()));
    is_told(&events).await;
    // GitGud knows it by now, and the form is still the one from before.
    assert_eq!(done(connect(&this, &at_one, "of-one")).await, Err(OTHER_ACCOUNT.into()));
    is_silent(&one).await;
    is_silent(&two).await;

    // The other one changes it while this one is asked.
    let connected = connect(&this, &at_two, "of-two");
    let (_, connection) = request(&two).await;
    set_server(&other, &at_one).unwrap();
    answer(connection, r#"{ "login": "me" }"#).await;
    assert_eq!(done(connected).await, Err(OTHER_SERVER.into()));
    is_told(&events).await;
    assert_eq!((server_of(&this), vault.token("github")), (Some(at_one), None));
}

#[tokio::test]
async fn a_sign_in_does_not_count_for_a_server_another_program_set() {
    let (_turn, this, _, other) = two_programs(|other| {
        other.oauth_set_client_id(active(other), "github".into(), "client".into()).unwrap();
    })
    .await;
    let server = github().await;
    let sign_in = || {
        let (core, profile) = (this.clone(), active(&this));
        tokio::spawn(async move { core.oauth_login(profile, "github".into()).await })
    };
    let running = sign_in();
    let (_, connection) = request(&server).await;
    answer(connection, r#"{ "device_code": "secret", "user_code": "A", "verification_uri": "https://github.invalid", "expires_in": 60, "interval": 0 }"#).await;
    answer(request(&server).await.1, r#"{ "access_token": "the-token" }"#).await;
    let (_, connection) = request(&server).await;
    set_server(&other, "https://own.invalid").unwrap();
    answer(connection, r#"{ "login": "octocat" }"#).await;
    assert_eq!(done(running).await, Err(OTHER_SERVER.into()));
    assert!(!this.github_token_status(active(&this)));

    set_server(&other, "").unwrap();
    this.hosting_servers(active(&this)).unwrap();
    set_server(&other, "https://own.invalid").unwrap();
    assert_eq!(done(sign_in()).await, Err(OTHER_ACCOUNT.into()));
    is_silent(&server).await;
}

#[tokio::test]
async fn a_change_is_for_the_server_that_shows() {
    let (_turn, this, events, other) =
        two_programs(|other| set_server(other, "https://one.invalid").unwrap()).await;
    let vault = Vault::new(active(&this).as_str());
    set_server(&other, "https://two.invalid").unwrap();
    vault.set_token("github", "of-two").unwrap();

    // The one that shows is not in the file, so nothing says that it worked.
    assert_eq!(set_server(&this, "https://one.invalid"), Err(OTHER_ACCOUNT.into()));
    is_told(&events).await;
    assert_eq!(server_of(&this).as_deref(), Some("https://two.invalid"));
    assert_eq!(vault.token("github").as_deref(), Some("of-two"));
    set_server(&this, "https://one.invalid").unwrap();
    assert_eq!(vault.token("github"), None);
    assert_eq!(server_of(&other).as_deref(), Some("https://one.invalid"));

    set_server(&other, "https://two.invalid").unwrap();
    vault.set_token("github", "of-two").unwrap();
    assert_eq!(this.github_disconnect(active(&this)), Err(OTHER_ACCOUNT.into()));
    assert_eq!(vault.token("github").as_deref(), Some("of-two"));
    this.github_disconnect(active(&this)).unwrap();
    assert_eq!(vault.token("github"), None);
}

/// Something else is saved, and this program knows the other server from then on.
#[tokio::test]
async fn an_interface_is_told_when_saving_brings_other_accounts() {
    let (_turn, this, events, other) = two_programs(|_| ()).await;
    this.update_settings(active(&this).as_str(), |s| s.discover_depth = 3).unwrap();
    set_server(&this, "https://one.invalid").unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!events.0.lock().unwrap().iter().any(|event| matches!(event, Event::AccountsChanged)));
    set_server(&other, "https://one.invalid").unwrap_err();
    set_server(&other, "https://two.invalid").unwrap();
    this.update_settings(active(&this).as_str(), |s| s.discover_depth = 2).unwrap();
    is_told(&events).await;
}

#[tokio::test]
async fn the_login_of_a_tracker_stays_with_its_address() {
    let (one, at_one) = listen().await;
    let (two, at_two) = listen().await;
    let set = |core: &Core, site: &str, key: &str| {
        let change = |s: &mut Settings| {
            s.jira.site_url = Some(site.into());
            s.trello.api_key = Some(key.into());
        };
        core.update_settings(active(core).as_str(), change).unwrap();
        for tracker in ["jira", "trello"] {
            Vault::new(active(core).as_str()).set_token(tracker, &format!("of-{key}")).unwrap();
        }
    };
    let (_turn, this, _, other) = two_programs(|other| set(other, &at_one, "one")).await;
    set_addresses(Addresses { trello: at_one.clone(), ..Addresses::default() });
    let profile = active(&this);
    let jira = this.jira_status(profile.clone()).unwrap().account.unwrap();
    let trello = this.trello_status(profile.clone()).unwrap().account.unwrap();
    set(&other, &at_two, "two");

    let listed = this.jira_list(jira.clone(), true, None, None, None, None);
    assert_eq!(soon(listed).await.err().as_deref(), Some(OTHER_ACCOUNT));
    let listed = this.trello_boards(trello);
    assert_eq!(soon(listed).await.err().as_deref(), Some(OTHER_ACCOUNT));
    // By now it is known, and still is not the one that showed.
    let listed = this.jira_list(jira, true, None, None, None, None);
    assert_eq!(soon(listed).await.err().as_deref(), Some(OTHER_ACCOUNT));
    let shown = this.jira_status(profile.clone()).unwrap();
    assert_eq!(shown.site_url.as_deref(), Some(at_two.as_str()));

    set(&other, &at_one, "one");
    let connected = this.jira_connect(profile.clone(), at_two, "".into(), "typed".into());
    assert_eq!(soon(connected).await, Err(OTHER_ACCOUNT.into()));
    assert_eq!(Vault::new(profile.as_str()).token("jira").as_deref(), Some("of-one"));
    is_silent(&one).await;
    is_silent(&two).await;
}

#[tokio::test]
async fn the_key_of_an_ai_provider_stays_with_the_server_in_the_file() {
    let (one, at_one) = listen().await;
    let (two, at_two) = listen().await;
    let save = |core: &Core, url: &str, key| save_ai(core, "one", url, key);
    let (_turn, this, events, other) = two_programs(|other| {
        save(other, &at_one, Some("of-one")).unwrap();
        other.ai_set_active(active(other), Some("one".into())).unwrap();
    })
    .await;
    let vault = Vault::new(active(&this).as_str());
    save(&other, &at_two, Some("of-two")).unwrap();

    let tmp = TempDir::new().unwrap();
    let repo = common::init_repo(&tmp);
    std::fs::write(repo.join("src/a.txt"), "changed").unwrap();
    let write = this.ai_generate_commit_message(active(&this), text(&repo), "all".into(), "".into());
    assert_eq!(soon(write).await, Err(OTHER_ACCOUNT.into()));
    is_told(&events).await;

    // Another path at the server that showed, and no key typed.
    save(&other, &at_one, Some("of-one")).unwrap();
    assert_eq!(save(&this, &format!("{at_two}/v2"), None), Err(OTHER_ACCOUNT.into()));
    assert_eq!(ai_url(&this, "one"), Some(at_one));
    save(&other, &at_two, Some("of-two")).unwrap();
    assert!(delete_ai(&this, "one").is_err());
    assert_eq!((ai_url(&this, "one"), vault.ai_key("one").as_deref()), (Some(at_two), Some("of-two")));
    is_silent(&one).await;
    is_silent(&two).await;
}

/// The key is too long for Windows, so the change is undone.
#[tokio::test]
async fn undoing_a_change_leaves_what_another_program_changed() {
    let (_turn, this, _, other) =
        two_programs(|other| save_ai(other, "one", ALPHA, Some("alpha-key")).unwrap()).await;
    save_ai(&other, "of the other", BETA, Some("beta-key")).unwrap();
    save_ai(&this, "one", ALPHA, Some(&"k".repeat(1300))).unwrap_err();
    assert_eq!(ai_url(&this, "of the other").as_deref(), Some(BETA));
    assert_eq!(Vault::new(active(&this).as_str()).ai_key("one").as_deref(), Some("alpha-key"));
}

fn github_server(settings: &mut Settings) -> &mut Option<String> {
    &mut settings.hosting.github_base_url
}

/// Between two steps of a change another program comes, and has to wait.
#[tokio::test]
async fn for_others_a_change_with_its_token_is_one_step() {
    let (_turn, _, _, other) = two_programs(|other| set_server(other, "https://one.invalid").unwrap()).await;
    let vault = Vault::new(active(&other).as_str());
    let github = Login::Integration("github");
    vault.set_token("github", "of-one").unwrap();
    let others = std::sync::Mutex::new(Vec::new());
    let interrupted = |saves: bool| {
        let mut mine = Settings::load().unwrap();
        let new = |url: &mut Option<String>| *url = Some("https://two.invalid".into());
        let done = mine.change_login(github, Some("of-two"), github_server, new, |settings, change| {
            let other = other.clone();
            let begun = std::thread::spawn(move || set_server(&other, "https://three.invalid"));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!begun.is_finished(), "it did not wait");
            others.lock().unwrap().push(begun);
            match saves {
                true => settings.change(change).map(drop).map_err(|e| e.to_string()),
                false => Err("cannot be saved".into()),
            }
        });
        let then = (Settings::load().unwrap().hosting.github_base_url, vault.token("github"));
        (done.is_ok(), others.lock().unwrap().pop().unwrap().join().unwrap(), then)
    };
    let (is_done, others, _) = interrupted(true);
    assert!(is_done);
    // What it wanted to change was not there any more.
    assert_eq!(others, Err(OTHER_ACCOUNT.into()));
    assert_eq!(server_of(&other).as_deref(), Some("https://two.invalid"));
    assert_eq!(vault.token("github").as_deref(), Some("of-two"));

    let (is_done, others, _) = interrupted(false);
    assert!(!is_done);
    others.unwrap();
    assert_eq!(server_of(&other).as_deref(), Some("https://three.invalid"));
    assert_eq!(vault.token("github"), None, "it was put back beside another server");
}

#[tokio::test]
async fn no_old_token_is_left_when_two_programs_change_at_once() {
    let (_turn, this, _, other) = two_programs(|_| ()).await;
    let vault = Vault::new(active(&this).as_str());
    for round in 0..20 {
        let start = format!("https://start-{round}.invalid");
        server_of(&this);
        set_server(&this, &start).unwrap();
        server_of(&other);
        vault.set_token("github", "old").unwrap();
        let changes = [(&this, "a"), (&other, "b"), (&this, "c")].map(|(core, name)| {
            let (core, url) = (core.clone(), format!("https://{name}-{round}.invalid"));
            std::thread::spawn(move || set_server(&core, &url))
        });
        let done = changes.map(|change| change.join().unwrap());
        assert!(done.iter().any(|done| done.is_ok()), "{done:?}");
        assert_eq!(vault.token("github"), None, "{round}");
        assert_eq!(server_of(&this), server_of(&other));
    }
}
