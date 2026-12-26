//! End-to-end tests for the `gud` binary (part 5a): graph render,
//! JSON mode, setup, version — against hermetic fixture repos in temp dirs.
//! Requires `git` on PATH (same assumption as the rest of the suite).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use gud_store::Settings;
use serde_json::Value;
use tempfile::TempDir;

fn gud(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gud")).args(args).output().expect("spawn gud")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").args(args).current_dir(dir).output().expect("spawn git");
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
}

/// Fixture history:
///
/// ```text
///            f1        (feature, off c1)
///           /
/// c1 --- c2 ----- m    (main; HEAD = merge commit)
///   ^
///   tag v1.0
/// ```
fn fixture() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path();
    git(p, &["init", "-b", "main"]);
    git(p, &["config", "user.name", "t"]);
    git(p, &["config", "user.email", "t@t"]);
    std::fs::write(p.join("a.txt"), "a").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-m", "c1"]);
    git(p, &["tag", "v1.0"]);
    git(p, &["checkout", "-b", "feature"]);
    std::fs::write(p.join("f.txt"), "f").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-m", "f1"]);
    git(p, &["checkout", "main"]);
    std::fs::write(p.join("b.txt"), "b").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-m", "c2"]);
    git(p, &["merge", "--no-ff", "-m", "merge feature", "feature"]);
    dir
}

#[test]
fn graph_renders_terminal_output() {
    let dir = fixture();
    let out = gud(&["graph", "--no-color", dir.path().to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(s.contains('●'), "graph dots: {s}");
    // Merge + side branch + refs + subjects all present.
    assert!(s.contains("merge feature"), "{s}");
    assert!(s.contains("f1"), "{s}");
    assert!(s.contains("(HEAD -> main)"), "head decoration: {s}");
    assert!(s.contains("v1.0"), "tag decoration: {s}");
    // Side branch pushes a second lane column → curve glyphs appear.
    assert!(s.contains('╭') || s.contains('╮') || s.contains('├'), "curves: {s}");
}

#[test]
fn graph_json_mode() {
    let dir = fixture();
    let out = gud(&["graph", "--json", dir.path().to_str().unwrap()]);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).expect("json on stdout");
    assert_eq!(v["head_branch"], "main");
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["is_head"], true);
    assert_eq!(rows[0]["subject"], "merge feature");
    assert_eq!(v["edges"].as_array().unwrap().len(), 4);
}

#[test]
fn graph_limit_flag() {
    let dir = fixture();
    let out = gud(&["graph", "--json", "-n", "2", dir.path().to_str().unwrap()]);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn graph_empty_repo() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-b", "main"]);
    let out = gud(&["graph", dir.path().to_str().unwrap()]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("(no commits)"));
    let out = gud(&["graph", "--json", dir.path().to_str().unwrap()]);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), 0);
}

#[test]
fn status_json_mode() {
    let dir = fixture();
    std::fs::write(dir.path().join("a.txt"), "changed").unwrap();
    let out = gud(&["status", "--json", dir.path().to_str().unwrap()]);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["branch"], "main");
    assert!(v["entries"].as_array().unwrap().iter().any(|e| e.to_string().contains("a.txt")));
}

#[test]
fn setup_json_mode() {
    let out = gud(&["setup", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["git_version"].as_str().unwrap().starts_with("git version"));
    assert_eq!(v["app_version"], env!("CARGO_PKG_VERSION"));
    assert!(v["helpers"].as_object().unwrap().contains_key("gud-askpass"));
    assert!(v["settings_path"].as_str().unwrap().ends_with("settings.toml"));
    assert!(v["shells"].is_array());
    // app_running is a bool (true only when the desktop app happens to run).
    assert!(v["app_running"].is_boolean());
}

#[test]
fn setup_human_mode_mentions_git() {
    let out = gud(&["setup"]);
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(s.contains("git:"), "{s}");
    assert!(s.contains("settings:"), "{s}");
}

#[test]
fn version_subcommand() {
    let out = gud(&["version"]);
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains(env!("CARGO_PKG_VERSION")), "{s}");
}

// ---- Phase 5 parts 5d + 5l: hosting CLI surface ----
//
// Hermetic by construction: `github/gitlab status` is local-only (asserts
// shape, not keyring state); the pr/issue tests rely on the origin check
// running BEFORE token lookup and any network call, so they never touch
// the credential store or the hosting APIs.

#[test]
fn github_status_json_shape() {
    let out = gud(&["github", "status", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["connected"].is_boolean());
    // `server` is present (null when no self-hosted root).
    assert!(v.get("server").is_some(), "{v}");
}

#[test]
fn gitlab_status_json_shape() {
    let out = gud(&["gitlab", "status", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["connected"].is_boolean());
    assert!(v.get("server").is_some(), "{v}");
}

#[test]
fn bitbucket_status_json_shape() {
    let out = gud(&["bitbucket", "status", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["connected"].is_boolean());
    // Cloud-only: the server key is present and always null.
    assert_eq!(v["server"], Value::Null, "{v}");
}

#[test]
fn codeberg_status_json_shape() {
    let out = gud(&["codeberg", "status", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["connected"].is_boolean());
}

#[test]
fn azure_status_json_shape() {
    let out = gud(&["azure", "status", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert!(v["connected"].is_boolean());
    // Cloud-only: the server key is present and always null.
    assert_eq!(v["server"], Value::Null, "{v}");
}

#[test]
fn pr_issue_commands_need_hosting_origin() {
    let dir = fixture();
    // No origin remote at all → deterministic "no GitHub/GitLab/Bitbucket/
    // Azure DevOps origin" error naming the self-hosted escape hatch
    // (checked before the token, so no keyring/network dependency).
    let out = gud(&["pr", "list", dir.path().to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("no GitHub/GitLab/Bitbucket/Azure DevOps/Codeberg origin remote"), "{err}");
    assert!(err.contains("--server-url"), "{err}");
    let out = gud(&["issue", "list", dir.path().to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("no GitHub/GitLab/Bitbucket/Azure DevOps/Codeberg origin remote"), "{err}");
}

/// Nothing is known without them, and nothing may take their place.
#[test]
fn settings_that_cannot_be_read_end_the_command() {
    let config = TempDir::new().unwrap();
    std::fs::create_dir(config.path().join("settings.toml")).unwrap();
    for args in [["github", "status"], ["jira", "disconnect"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_gud"))
            .args(args)
            .env("GUD_CONFIG_DIR", config.path())
            .output()
            .expect("spawn gud");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{error}");
        assert!(error.contains("settings.toml could not be read"), "{error}");
    }
}

/// The token of the browser is for github.com, and would go to that server.
#[test]
fn nothing_goes_to_a_server_it_was_not_made_for() {
    let config = TempDir::new().unwrap();
    let file = config.path().join("settings.toml");
    let settings = "[hosting]\ngithub_base_url = \"http://127.0.0.1:9\" # ours\n";
    std::fs::write(&file, settings).unwrap();
    for (args, reason) in [
        (&["github", "login", "--client-id", "x"][..], "is not for the configured server"),
        (&["github", "connect", "t", "--server-url", "http://me:secret@127.0.0.1:9"], "has a login in it"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_gud"))
            .args(args)
            .env("GUD_CONFIG_DIR", config.path())
            .output()
            .expect("spawn gud");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{error}");
        assert!(error.contains(reason) && !error.contains("secret"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), settings);
    }
}

/// The desktop app can change the active profile while a server is asked.
#[test]
fn an_account_goes_to_the_profile_it_was_asked_for() {
    let config = TempDir::new().unwrap();
    let list = |active: &str| {
        let profile = |id: &str| format!("[[profiles]]\nid = \"{id}\"\nname = \"{id}\"\n");
        let text = format!("active = \"{active}\"\n\n{}\n{}", profile("default"), profile("work"));
        std::fs::write(config.path().join("profiles.toml"), text).unwrap();
    };
    list("default");
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let command = Command::new(env!("CARGO_BIN_EXE_gud"))
        .args(["jira", "connect", "made-up", "--url", &address])
        .env("GUD_CONFIG_DIR", config.path())
        .env("GUD_TEST_SECRETS", "memory")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gud");
    let (mut asked, _) = server.accept().unwrap();
    let mut request = [0; 4096];
    assert!(asked.read(&mut request).unwrap() > 0);
    list("work");
    let user = r#"{"name":"ada","displayName":"Ada","accountId":"1","active":true}"#;
    let head =
        format!("content-type: application/json\r\ncontent-length: {}\r\nconnection: close", user.len());
    write!(asked, "HTTP/1.1 200 OK\r\n{head}\r\n\r\n{user}").unwrap();
    let out = command.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let site = |id: &str| {
        let settings = Settings::read_from(config.path(), id, Duration::ZERO).unwrap().0;
        settings.jira.site_url
    };
    assert_eq!((site("default"), site("work")), (Some(address), None));

    // This one looks in Windows, where the token of a test has no place.
    list("default");
    let status = Command::new(env!("CARGO_BIN_EXE_gud"))
        .args(["jira", "status", "--json"])
        .env("GUD_CONFIG_DIR", config.path())
        .output()
        .expect("spawn gud");
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["connected"], false, "the token is in the Credential Manager");
}

#[test]
fn github_connect_without_token_is_usage_error() {
    let out = gud(&["github", "connect"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage"));
}

#[test]
fn platform_usage_errors_exit_2() {
    // Parse/validation failures never touch the network or keyring.
    for bad in [
        vec!["pr"],
        vec!["pr", "view"],
        vec!["pr", "comment", "1"],
        vec!["github", "bogus"],
        vec!["issue", "connect"],
        vec!["gitlab"],
        vec!["gitlab", "bogus"],
        vec!["gitlab", "connect"],
    ] {
        let out = gud(&bad);
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
    }
}
