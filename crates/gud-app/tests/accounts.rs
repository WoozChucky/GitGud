//! Accounts while something else happens: the profile is switched or deleted
//! before the provider answers, a second sign-in starts, or nobody waits any
//! more. The provider is a server in this file; nothing leaves the computer.

mod common;

use std::future::Future;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use common::Events;
use gud_app::addresses::{set_addresses, Addresses};
use gud_app::sign_in::{GitHubAddresses, GitLabAddresses};
use gud_app::{Core, Event};
use gud_integrations::oauth::{OAUTH_CALLBACK_PATH, OAUTH_CALLBACK_PORT};
use gud_store::credentials::PROVIDERS;
use gud_store::{ProfileDraft, Vault};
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
        let _ = core.vault().unwrap().delete_token(provider); // there may be none
    }
    (turn, core, events)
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
    core.hosting_set_server("github".into(), address.clone()).unwrap();

    let connect = tokio::spawn({
        let core = core.clone();
        async move { core.github_connect(" the-token ".into()).await }
    });
    let (head, connection) = request(&server).await;
    assert!(head.starts_with("GET /api/v3/user ") && head.contains("Bearer the-token"), "{head}");
    core.switch_profile(other.clone()).unwrap();
    answer(connection, r#"{ "login": "octocat" }"#).await;
    assert_eq!(done(connect).await, Ok("octocat".into()));
    assert_eq!(Vault::new(&asked).token("github").as_deref(), Some("the-token"));
    assert_eq!(Vault::new(&other).token("github"), None);
    assert!(!core.github_token_status());

    // Jira also keeps the address, which has to go the same way.
    let connect = tokio::spawn({
        let (core, address) = (core.clone(), address.clone());
        async move { core.jira_connect(address, "".into(), "jira-token".into()).await }
    });
    let (_, connection) = request(&server).await;
    core.switch_profile(asked.clone()).unwrap();
    answer(connection, r#"{ "name": "me", "accountId": "me" }"#).await;
    assert_eq!(done(connect).await, Ok("me".into()));
    let status = core.jira_status();
    assert_eq!((status.connected, status.site_url), (false, None));
    core.switch_profile(other).unwrap();
    let status = core.jira_status();
    assert_eq!((status.connected, status.site_url), (true, Some(address)));
}

#[tokio::test]
async fn a_token_for_a_profile_that_was_deleted_is_not_stored() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let home = core.list_profiles().unwrap().active;
    let asked = add_profile(&core, "Deleted");
    core.switch_profile(asked.clone()).unwrap();
    core.hosting_set_server("gitlab".into(), address).unwrap();

    let connect = tokio::spawn({
        let core = core.clone();
        async move { core.gitlab_connect("the-token".into()).await }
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
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();

    let mut sign_in = Box::pin({
        let core = core.clone();
        async move { core.oauth_login("github".into()).await }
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
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();

    let sign_in = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login("github".into()).await }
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
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();
    let sign_in = || {
        let core = core.clone();
        tokio::spawn(async move { core.oauth_login("github".into()).await })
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
    assert!(!core.github_token_status());
    assert!(events.0.lock().unwrap().is_empty(), "there was no code to show");
}

#[tokio::test]
async fn a_token_is_stored_although_nobody_waits_any_more() {
    let (_turn, core, _) = fresh().await;
    let (server, address) = listen().await;
    let id = add_profile(&core, "Left");
    core.switch_profile(id.clone()).unwrap();
    core.hosting_set_server("github".into(), address).unwrap();

    let caller = tokio::spawn({
        let core = core.clone();
        async move { core.github_connect("the-token".into()).await }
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
    core.hosting_set_server("github".into(), address.clone()).unwrap();
    core.store_token(&Vault::new(&id), "github", "the-token").unwrap();
    let repo = tempfile::tempdir().unwrap();
    for args in [&["init", "-q"][..], &["remote", "add", "origin", &format!("{address}/o/r.git")]] {
        let git = std::process::Command::new("git").current_dir(&repo).args(args).status().unwrap();
        assert!(git.success());
    }

    let caller = tokio::spawn({
        let (core, path) = (core.clone(), repo.path().display().to_string());
        async move { core.repo_pr_merge(path, 7, "squash".into()).await }
    });
    tokio::task::yield_now().await; // it has begun, and asks Git for the remote
    abandon(caller).await;
    let (head, _connection) = request(&server).await;
    assert!(head.starts_with("PUT /api/v3/repos/o/r/pulls/7/merge "), "{head}");
}

#[tokio::test]
async fn only_cancel_ends_a_sign_in() {
    let (_turn, core, _) = fresh().await;
    let server = github().await;
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();
    let caller = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login("github".into()).await }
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
    core.oauth_set_client_id("gitlab".into(), "client".into()).unwrap();
    let sign_in = tokio::spawn({
        let core = core.clone();
        async move { core.oauth_login("gitlab".into()).await }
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
    assert!(core.gitlab_token_status());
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
    is_stopped("github", soon(core.github_connect("t".into())).await.map(drop));
    is_stopped("gitlab", soon(core.gitlab_connect("t".into())).await.map(drop));
    is_stopped("bitbucket", soon(core.bitbucket_connect("t".into())).await.map(drop));
    is_stopped("codeberg", soon(core.codeberg_connect("t".into())).await.map(drop));
    is_stopped("azure", soon(core.azure_connect("example".into(), "t".into())).await.map(drop));
    is_stopped("trello", soon(core.trello_connect("k".into(), "t".into())).await.map(drop));
    let jira = core.jira_connect("https://gitgud.invalid".into(), "a@b".into(), "t".into());
    is_stopped("jira", soon(jira).await.map(drop));
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();
    is_stopped("sign-in", soon(core.oauth_login("github".into())).await.map(drop));
}
