//! Accounts while something else happens: the profile is switched or deleted
//! before the provider answers, or a second sign-in starts. The provider is a
//! server in this file; nothing leaves the computer.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::Events;
use gud_app::Core;
use gud_store::credentials::PROVIDERS;
use gud_store::{ProfileDraft, Vault};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, MutexGuard};
use tokio::task::JoinHandle;

/// Settings and environment belong to the whole process, so the tests here
/// take turns, and each starts with an empty settings folder and no login.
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

async fn soon<T>(what: impl std::future::Future<Output = T>) -> T {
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

/// The next request without a body, and the connection that waits for its answer.
async fn request(server: &TcpListener) -> (String, TcpStream) {
    let (mut connection, _) = soon(server.accept()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(soon(connection.read_u8()).await.unwrap());
    }
    (String::from_utf8(head).unwrap(), connection)
}

async fn answer(mut connection: TcpStream, body: &str) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
    let text = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    connection.write_all(text.as_bytes()).await.unwrap();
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
async fn a_second_sign_in_ends_the_first() {
    let (_turn, core, events) = fresh().await;
    // Stands in for the way to github.com, and never answers.
    let (proxy, address) = listen().await;
    std::env::set_var("HTTPS_PROXY", address);
    std::env::remove_var("NO_PROXY");
    core.oauth_set_client_id("github".into(), "client".into()).unwrap();
    let sign_in = || {
        let core = core.clone();
        tokio::spawn(async move { core.oauth_login("github".into()).await })
    };

    let first = sign_in();
    let (head, _first_connection) = request(&proxy).await;
    assert!(head.starts_with("CONNECT github.com:443 "), "{head}");
    assert!(!first.is_finished());

    let second = sign_in();
    assert_eq!(done(first).await, Ok(None));
    let (_, _second_connection) = request(&proxy).await;
    assert!(!second.is_finished(), "only the first one ends");

    core.oauth_cancel().unwrap();
    assert_eq!(done(second).await, Ok(None));
    assert!(!core.github_token_status());
    assert!(events.0.lock().unwrap().is_empty(), "there was no code to show");
    std::env::remove_var("HTTPS_PROXY");
}
