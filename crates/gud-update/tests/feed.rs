//! From the feed to a verified installer, against a server on this computer.
//! The signatures were made by Tauri's own tool, see `fixtures/README.md`.

use std::future::Future;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gud_update::{verify, Offer, Refused, UpdateError, Updater};
use serde_json::{json, Value};

const KEY: &str = include_str!("fixtures/key.pub");
const NEW: &[u8] = include_bytes!("fixtures/new.bin");
const NEW_SIGNATURE: &str = include_str!("fixtures/new.sig");
const OLD: &[u8] = include_bytes!("fixtures/old.bin");
const OLD_SIGNATURE: &str = include_str!("fixtures/old.sig");
/// For the new one, without a version.
const UNVERSIONED: &str = include_str!("fixtures/unversioned.sig");
/// For the new one, by somebody else.
const OTHER_KEY: &str = include_str!("fixtures/other-key.sig");
/// For the new one, with a key of its own and in the older way, without a hash.
const UNHASHED: &str = include_str!("fixtures/unhashed.sig");
const UNHASHED_KEY: &str = include_str!("fixtures/unhashed.pub");
/// Signed, but no program.
const PAGE: &[u8] = include_bytes!("fixtures/page.bin");
const PAGE_SIGNATURE: &str = include_str!("fixtures/page.sig");

// ---- a server that says what it is told ----

struct Reply {
    head: String,
    body: Vec<u8>,
    /// Says nothing more, but does not hang up either.
    goes_quiet: bool,
}

fn status(line: &str) -> Reply {
    Reply { head: format!("{line}\r\nContent-Length: 0"), body: Vec::new(), goes_quiet: false }
}

fn moved(to: &str) -> Reply {
    status(&format!("302 Found\r\nLocation: {to}"))
}

fn sends(body: impl Into<Vec<u8>>) -> Reply {
    let body = body.into();
    Reply { head: format!("200 OK\r\nContent-Length: {}", body.len()), body, goes_quiet: false }
}

struct Server {
    base: String,
    /// Path and headers of each request.
    asked: Arc<Mutex<Vec<String>>>,
}

/// Answers `/feed` and `/file`, and hangs up on `/hangs-up`. The two are told the
/// address of the server.
fn serve(feed: impl FnOnce(&str) -> Reply, file: impl FnOnce(&str) -> Reply) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let replies = Arc::new([("/feed", feed(&base)), ("/file", file(&base))]);
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let (replies, log) = (replies.clone(), log.clone());
            std::thread::spawn(move || answer(connection.unwrap(), &*replies, &log));
        }
    });
    Server { base, asked }
}

fn answer(mut connection: TcpStream, replies: &[(&str, Reply)], log: &Mutex<Vec<String>>) {
    let lines = BufReader::new(connection.try_clone().unwrap()).lines();
    let request: Vec<String> = lines.map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
    let Some(path) = request.first().and_then(|line| line.split([' ', '?']).nth(1)) else { return };
    if path == "/hangs-up" {
        return;
    }
    let missing = status("404 Not Found");
    let reply = replies.iter().find(|(name, _)| *name == path).map_or(&missing, |(_, reply)| reply);
    log.lock().unwrap().push(request.join("\n").to_lowercase());
    // The other side may have hung up.
    let _ = write!(connection, "HTTP/1.1 {}\r\nConnection: close\r\n\r\n", reply.head);
    let _ = connection.write_all(&reply.body);
    let _ = connection.flush();
    if reply.goes_quiet {
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn announcement(base: &str, version: &str, signature: &str) -> Value {
    json!({
        "version": version,
        "notes": "What is new",
        "pub_date": "2026-12-24T10:00:00Z",
        "platforms": { "windows-x86_64": { "url": format!("{base}/file"), "signature": signature } },
    })
}

fn announces(version: &'static str, signature: &'static str) -> impl Fn(&str) -> Reply {
    move |base| sends(announcement(base, version, signature).to_string())
}

fn nothing(_: &str) -> Reply {
    status("404 Not Found")
}

/// GitGud 1.5.0, which is patient for a second and takes a kilobyte.
fn updater(server: &Server) -> Updater {
    Updater::new("1.5.0")
        .with_feed(&format!("{}/feed", server.base), KEY)
        .with_limits(Duration::from_secs(1), 1024)
}

fn run<T>(work: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let limit = Duration::from_secs(20);
    runtime.block_on(async { tokio::time::timeout(limit, work).await }).expect("it takes for ever")
}

fn check(server: &Server) -> Result<Option<Offer>, UpdateError> {
    run(updater(server).check())
}

/// Received bytes and all of them, each time there were more.
type Progress = Vec<(u64, Option<u64>)>;

/// What comes of an offer, with the progress on the way.
fn download(server: &Server) -> (Result<(), UpdateError>, Progress) {
    let offer = check(server).unwrap().expect("no offer");
    let mut progress = Vec::new();
    let result = run(updater(server).download(&offer, |received, total| progress.push((received, total))));
    (result.map(|ready| assert_eq!(ready.version(), offer.version)), progress)
}

fn refused(file: &'static [u8], signature: &'static str) -> Refused {
    let server = serve(announces("2.0.0", signature), move |_| sends(file));
    match download(&server).0 {
        Err(UpdateError::Refused(reason)) => reason,
        other => panic!("not refused, but {other:?}"),
    }
}

// ---- signatures ----

#[test]
fn accepts_the_genuine_file() {
    let server = serve(announces("v2.0.0", NEW_SIGNATURE), |_| sends(NEW));
    let offer = check(&server).unwrap().unwrap();
    assert_eq!(offer.version, "2.0.0");
    assert_eq!(offer.notes.as_deref(), Some("What is new"));
    assert_eq!(offer.date.as_deref(), Some("2026-12-24T10:00:00Z"));

    let (result, progress) = download(&server);
    result.unwrap();
    let size = NEW.len() as u64;
    assert_eq!(progress.last(), Some(&(size, Some(size))));
    let asked = server.asked.lock().unwrap();
    // And not which version somebody runs.
    let named = |request: &String| request.lines().any(|line| line == "user-agent: gitgud");
    assert!(asked.iter().all(named), "{asked:?}");
}

#[test]
fn refuses_a_file_with_one_changed_byte() {
    let mut changed = NEW.to_vec();
    *changed.last_mut().unwrap() ^= 1;
    assert!(matches!(refused(changed.leak(), NEW_SIGNATURE), Refused::Signature(_)));
}

#[test]
fn refuses_an_old_installer_announced_as_new() {
    assert!(matches!(
        refused(OLD, OLD_SIGNATURE),
        Refused::OtherVersion { signed, announced } if signed == "1.0.0" && announced == "2.0.0"
    ));
}

#[test]
fn refuses_a_signature_without_a_version() {
    assert!(matches!(refused(NEW, UNVERSIONED), Refused::NoVersion));
}

#[test]
fn refuses_another_key() {
    assert!(matches!(refused(NEW, OTHER_KEY), Refused::Signature(_)));
}

#[test]
fn refuses_a_signature_without_a_hash() {
    assert!(matches!(verify(NEW, UNHASHED, UNHASHED_KEY, "2.0.0"), Err(Refused::Signature(_))));
}

#[test]
fn refuses_broken_base64_and_does_not_blame_the_network() {
    for broken in ["", "not base64!", "bm8gc2lnbmF0dXJl"] {
        assert!(matches!(refused(NEW, broken), Refused::Signature(_)), "{broken}");
        assert!(matches!(verify(NEW, NEW_SIGNATURE, broken, "2.0.0"), Err(Refused::Key(_))), "{broken}");
    }
    let error = UpdateError::from(Refused::NoVersion).to_string();
    assert!(error.starts_with("The update was refused, because its signature is not valid"), "{error}");
}

#[test]
fn a_changed_comment_does_not_give_an_installer_another_version() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let text = String::from_utf8(STANDARD.decode(OLD_SIGNATURE).unwrap()).unwrap();
    let forged = STANDARD.encode(text.replace("version:1.0.0", "version:2.0.0"));
    assert!(matches!(verify(OLD, &forged, KEY, "2.0.0"), Err(Refused::Signature(_))));
    assert!(verify(OLD, OLD_SIGNATURE, KEY, "v1.0.0").is_ok());
}

// ---- nothing to do ----

#[test]
fn offers_nothing_for_the_same_or_an_older_version() {
    // Neither needs an installer for this computer.
    for version in ["1.5.0", "v1.5.0", "1.4.9", "1.5.0-beta.1"] {
        let server = serve(move |_| sends(json!({ "version": version }).to_string()), nothing);
        assert!(check(&server).unwrap().is_none(), "{version}");
    }
}

#[test]
fn offers_nothing_without_content() {
    let server = serve(|_| Reply { head: "204 No Content".into(), ..sends("") }, nothing);
    assert!(check(&server).unwrap().is_none());
}

#[test]
fn unknown_fields_and_a_name_in_place_of_a_version_are_fine() {
    let feed = |base: &str| {
        let mut feed = announcement(base, "2.0.0", NEW_SIGNATURE);
        feed["name"] = feed["version"].take();
        feed.as_object_mut().unwrap().remove("version");
        feed["pub_date"] = "tomorrow".into();
        feed["mood"] = "good".into();
        sends(feed.to_string())
    };
    assert_eq!(check(&serve(feed, nothing)).unwrap().unwrap().version, "2.0.0");
}

// ---- what goes wrong ----

#[test]
fn a_missing_feed_means_nothing_was_published() {
    let error = check(&serve(nothing, nothing)).unwrap_err();
    assert!(matches!(error, UpdateError::NotPublished), "{error}");
}

#[test]
fn a_server_in_trouble_is_not_a_missing_release() {
    let error = check(&serve(|_| status("503 Service Unavailable"), nothing)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "The update server could not be reached: it answered 503 Service Unavailable"
    );
}

#[test]
fn nobody_there() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", taken.local_addr().unwrap());
    drop(taken);
    let error = check(&Server { base, asked: Arc::default() }).unwrap_err();
    assert!(matches!(error, UpdateError::Unreachable(_)), "{error}");
}

#[test]
fn a_feed_that_is_not_one() {
    let endless = vec![b' '; 2 << 20];
    for feed in [&b"<html>"[..], b"{", b"[]", b"{\"version\": \"new\"}", b"", &endless] {
        let error = check(&serve(|_| sends(feed), nothing)).unwrap_err();
        assert!(matches!(error, UpdateError::Unreadable(_)), "{error}");
    }
}

#[test]
fn a_release_for_other_computers() {
    let feed = r#"{"version": "2.0.0", "platforms": {"windows-aarch64": {"url": "https://a.example", "signature": ""}}}"#;
    let error = check(&serve(|_| sends(feed), nothing)).unwrap_err();
    assert!(matches!(error, UpdateError::NoInstaller), "{error}");
}

/// Installed copies up to 0.1.4 choose the same.
#[test]
fn the_entry_for_this_kind_of_installer_goes_first() {
    let feed = |base: &str| {
        let mut feed = announcement(base, "2.0.0", NEW_SIGNATURE);
        let entry = feed["platforms"]["windows-x86_64"].take();
        feed["platforms"] = json!({
            "windows-x86_64": { "url": format!("{base}/other"), "signature": "" },
            "windows-x86_64-nsis": entry,
        });
        sends(feed.to_string())
    };
    download(&serve(feed, |_| sends(NEW))).0.unwrap();
}

/// They end up in a message.
#[test]
fn a_broken_feed_is_not_quoted_at_length() {
    let long = "9".repeat(3000);
    for feed in [
        json!({ "version": long }),
        json!({ "version": format!("2.0.0-{long}") }),
        json!({ "version": "2.0.0", "platforms": long }),
    ] {
        let error = check(&serve(|_| sends(feed.to_string()), nothing)).unwrap_err();
        assert!(matches!(error, UpdateError::Unreadable(_)), "{error}");
        let text = error.to_string();
        assert!(text.contains("999") && text.chars().count() < 250, "{text}");
    }
}

/// GitHub sends downloads on to an address that lets whoever has it download.
#[test]
fn a_message_does_not_contain_the_address() {
    let away = |_: &str| moved("/hangs-up?sig=SECRET");
    let error = download(&serve(announces("2.0.0", NEW_SIGNATURE), away)).0.unwrap_err();
    let text = format!("{error} {error:?}");
    assert!(text.contains("error sending request"), "{text}");
    assert!(!text.contains("SECRET") && !text.contains("127.0.0.1"), "{text}");
}

#[test]
fn a_file_that_is_missing() {
    let (result, progress) = download(&serve(announces("2.0.0", NEW_SIGNATURE), nothing));
    let error = result.unwrap_err().to_string();
    assert_eq!(error, "The update server could not be reached: it answered 404 Not Found");
    assert!(progress.is_empty());
}

#[test]
fn a_download_that_stops() {
    let quiet = |_: &str| Reply {
        head: "200 OK\r\nContent-Length: 33".into(),
        body: NEW[..10].into(),
        goes_quiet: true,
    };
    let error = download(&serve(announces("2.0.0", NEW_SIGNATURE), quiet)).0.unwrap_err();
    assert!(matches!(error, UpdateError::Stalled), "{error}");
}

#[test]
fn a_feed_that_never_answers() {
    let quiet =
        |_: &str| Reply { head: "200 OK\r\nContent-Length: 10".into(), body: Vec::new(), goes_quiet: true };
    let error = check(&serve(quiet, nothing)).unwrap_err();
    assert_eq!(error.to_string(), "The update server could not be reached: it did not answer in time");
}

#[test]
fn a_download_that_breaks_off() {
    let half = |_: &str| Reply { head: "200 OK\r\nContent-Length: 33".into(), ..sends(&NEW[..10]) };
    let error = download(&serve(announces("2.0.0", NEW_SIGNATURE), half)).0.unwrap_err();
    assert!(matches!(error, UpdateError::Interrupted(_)), "{error}");
}

#[test]
fn a_redirect_is_followed_but_not_to_an_insecure_address() {
    let server = serve(|_| moved("/file"), |base| sends(announcement(base, "2.0.0", "").to_string()));
    assert_eq!(check(&server).unwrap().unwrap().version, "2.0.0");

    // Nothing is sent there: the name does not even exist.
    let away = |_: &str| moved("http://updates.example.invalid/file");
    let error = check(&serve(away, nothing)).unwrap_err();
    assert!(matches!(error, UpdateError::Insecure), "{error}");
    let error = download(&serve(announces("2.0.0", NEW_SIGNATURE), away)).0.unwrap_err();
    assert!(matches!(error, UpdateError::Insecure), "{error}");
}

#[test]
fn an_insecure_address_for_the_file() {
    let feed = |_: &str| sends(announcement("http://updates.example.invalid", "2.0.0", "").to_string());
    let error = download(&serve(feed, nothing)).0.unwrap_err();
    assert!(matches!(error, UpdateError::Insecure), "{error}");
}

#[test]
fn a_file_that_is_too_large() {
    // Announced as such: nothing of it is read. With the real limit.
    let huge = |_: &str| Reply { head: "200 OK\r\nContent-Length: 600000000".into(), ..sends("MZ") };
    let server = serve(announces("2.0.0", NEW_SIGNATURE), huge);
    let updater = Updater::new("1.5.0").with_feed(&format!("{}/feed", server.base), KEY);
    let offer = run(updater.check()).unwrap().unwrap();
    let result = run(updater.download(&offer, |_, _| panic!("some of it was read")));
    assert!(matches!(result, Err(UpdateError::TooLarge)), "{result:?}");

    // Not announced.
    let endless = |_: &str| Reply { head: "200 OK".into(), ..sends(vec![b'M'; 5000]) };
    let (result, _) = download(&serve(announces("2.0.0", NEW_SIGNATURE), endless));
    assert!(matches!(result, Err(UpdateError::TooLarge)), "{result:?}");
}

#[test]
fn a_signed_file_that_is_no_program() {
    assert!(verify(PAGE, PAGE_SIGNATURE, KEY, "2.0.0").is_ok());
    let error = download(&serve(announces("2.0.0", PAGE_SIGNATURE), |_| sends(PAGE))).0.unwrap_err();
    assert!(matches!(error, UpdateError::NoProgram), "{error}");
}

#[test]
fn works_without_content_length() {
    let unknown = |_: &str| Reply { head: "200 OK".into(), ..sends(NEW) };
    let (result, progress) = download(&serve(announces("2.0.0", NEW_SIGNATURE), unknown));
    result.unwrap();
    assert_eq!(progress.last(), Some(&(NEW.len() as u64, None)));
}

// ---- where updates come from ----

#[test]
fn key_and_feed_equal_those_in_tauri_conf() {
    let conf: Value = serde_json::from_str(include_str!("../../../app/src-tauri/tauri.conf.json")).unwrap();
    let updater = &conf["plugins"]["updater"];
    assert_eq!(updater["pubkey"], gud_update::PUBLIC_KEY);
    assert_eq!(updater["endpoints"], json!([gud_update::FEED]));
    // What installed copies expect of a release; `tauri build` reads it too.
    assert_eq!(updater["requireSignedVersion"], true);
    assert!(gud_update::FEED.starts_with("https://"));
}
