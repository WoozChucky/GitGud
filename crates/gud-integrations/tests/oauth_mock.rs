//! Mock-server tests for the OAuth PKCE flow (Phase 5 part 5m).
//!
//! Pattern: gitlab_mock.rs (scripted response queue + request capture,
//! raw TcpListener). Fully hermetic — no github.com / gitlab.com calls.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use gud_integrations::oauth::{self, Pkce};
use gud_integrations::{GitLabAdapter, HostingAdapter, IntegrationsError};

#[derive(Debug)]
struct Recorded {
    method: String,
    /// Path + query, e.g. `/token`.
    path: String,
    /// Lowercased header names.
    headers: Vec<(String, String)>,
    body: String,
}

type Canned = (&'static str, &'static str, Vec<(&'static str, &'static str)>);

/// Scripted mock: serves one canned `(status, body, headers)` per
/// request, in order; extra requests get a 500 (detects surprise calls).
/// Returns the base URL and a receiver of the recorded requests.
/// (Duplicated from gitlab_mock.rs — integration tests are separate
/// crates and cannot share modules.)
async fn mock_server(responses: Vec<Canned>) -> (String, mpsc::Receiver<Recorded>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel(16);
    let responses = std::sync::Arc::new(responses);
    tokio::spawn(async move {
        let mut idx = 0usize;
        loop {
            let (mut sock, _peer) = listener.accept().await.unwrap();
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 8192];
            loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                    let cl: usize = head
                        .lines()
                        .find_map(|l| {
                            let (name, val) = l.split_once(':')?;
                            if name.eq_ignore_ascii_case("content-length") {
                                val.trim().parse().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + cl {
                        break;
                    }
                }
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            let raw = String::from_utf8_lossy(&buf).to_string();
            let mut lines = raw.split("\r\n");
            let req_line = lines.next().unwrap_or_default();
            let mut rp = req_line.split(' ');
            let recorded = Recorded {
                method: rp.next().unwrap_or_default().to_string(),
                path: rp.next().unwrap_or_default().to_string(),
                headers: lines
                    .by_ref()
                    .take_while(|l| !l.is_empty())
                    .filter_map(|l| l.split_once(':'))
                    .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                    .collect(),
                body: raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_string(),
            };
            let _ = tx.send(recorded).await;
            let (status, body, headers) = responses.get(idx).cloned().unwrap_or((
                "500 Internal Server Error",
                "{\"error\":\"queue exhausted\"}",
                Vec::new(),
            ));
            idx += 1;
            let mut resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in &headers {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str(&format!("\r\n{body}"));
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), rx)
}

fn ok(body: &'static str) -> Canned {
    ("200 OK", body, vec![])
}

fn header(rec: &Recorded, name: &str) -> String {
    rec.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// A port nothing is listening on (bind, read the port, drop). Small
/// inherent race, negligible on loopback in a test run.
async fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

/// Connect with retries: the spawned `wait_for_redirect` binds its
/// listener asynchronously.
async fn connect_retry(port: u16) -> TcpStream {
    for _ in 0..200 {
        if let Ok(s) = TcpStream::connect(("127.0.0.1", port)).await {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("could not connect to the loopback listener on port {port}");
}

async fn send_get(port: u16, target: &str) -> String {
    let mut sock = connect_retry(port).await;
    sock.write_all(
        format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut resp = Vec::new();
    sock.read_to_end(&mut resp).await.unwrap();
    String::from_utf8_lossy(&resp).into_owned()
}

// ---- loopback redirect wait ----

#[tokio::test]
async fn loopback_wait_returns_code_on_state_match() {
    let port = free_port().await;
    let pkce = Pkce::generate();
    let state = pkce.state.clone();
    let wait_state = state.clone();
    let wait =
        tokio::spawn(
            async move { oauth::wait_for_redirect(port, &wait_state, Duration::from_secs(10)).await },
        );
    let resp = send_get(port, &format!("/callback?code=CODE123&state={state}")).await;
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert!(resp.contains("Sign-in complete"), "{resp}");
    let code = wait.await.unwrap().unwrap();
    assert_eq!(code, "CODE123");
}

#[tokio::test]
async fn loopback_wait_percent_decodes_code() {
    let port = free_port().await;
    let state = "S3";
    let wait =
        tokio::spawn(async move { oauth::wait_for_redirect(port, state, Duration::from_secs(10)).await });
    // GitHub codes are alphanumeric, but the parser must decode anyway.
    let resp = send_get(port, &format!("/callback?code=a%2Fb&state={state}")).await;
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(wait.await.unwrap().unwrap(), "a/b");
}

#[tokio::test]
async fn loopback_wait_state_mismatch_is_hard_error() {
    let port = free_port().await;
    let wait =
        tokio::spawn(
            async move { oauth::wait_for_redirect(port, "EXPECTED", Duration::from_secs(10)).await },
        );
    let resp = send_get(port, "/callback?code=C&state=WRONG").await;
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request"), "{resp}");
    let err = wait.await.unwrap().unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().contains("state mismatch"), "{err}");
}

#[tokio::test]
async fn loopback_wait_provider_error_redirect() {
    let port = free_port().await;
    let wait =
        tokio::spawn(async move { oauth::wait_for_redirect(port, "S", Duration::from_secs(10)).await });
    let resp = send_get(port, "/callback?error=access_denied&state=S").await;
    assert!(resp.starts_with("HTTP/1.1 400 Bad Request"), "{resp}");
    let err = wait.await.unwrap().unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().contains("access_denied"), "{err}");
}

#[tokio::test]
async fn loopback_wait_ignores_other_paths_then_succeeds() {
    let port = free_port().await;
    let state = "S4";
    let wait =
        tokio::spawn(async move { oauth::wait_for_redirect(port, state, Duration::from_secs(10)).await });
    // A browser hits /favicon.ico first; the wait must survive it.
    let resp = send_get(port, "/favicon.ico").await;
    assert!(resp.starts_with("HTTP/1.1 404 Not Found"), "{resp}");
    let resp = send_get(port, &format!("/callback?code=C2&state={state}")).await;
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(wait.await.unwrap().unwrap(), "C2");
}

#[tokio::test]
async fn loopback_wait_times_out_without_a_request() {
    let port = free_port().await;
    let err = oauth::wait_for_redirect(port, "S", Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().to_lowercase().contains("timed out"), "{err}");
}

// ---- token exchange ----

#[tokio::test]
async fn exchange_token_success_and_form_shape() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"access_token":"gho_ABC","token_type":"bearer","scope":"repo"}"#)]).await;
    let token =
        oauth::exchange_token_at(&format!("{base}/token"), "Iv1.client", "CODE", "VERIFIER").await.unwrap();
    assert_eq!(token.access_token, "gho_ABC");
    assert_eq!(token.token_type, "bearer");
    assert_eq!(token.scope.as_deref(), Some("repo"));

    let r = rx.recv().await.unwrap();
    assert_eq!(r.method, "POST");
    assert_eq!(r.path, "/token");
    assert_eq!(header(&r, "content-type"), "application/x-www-form-urlencoded");
    assert_eq!(header(&r, "accept"), "application/json");
    assert!(r.body.contains("grant_type=authorization_code"), "{}", r.body);
    assert!(r.body.contains("client_id=Iv1.client"), "{}", r.body);
    assert!(r.body.contains("code=CODE"), "{}", r.body);
    assert!(r.body.contains("code_verifier=VERIFIER"), "{}", r.body);
    assert!(r.body.contains("redirect_uri=http%3A%2F%2Flocalhost%3A8764%2Fcallback"), "{}", r.body);
}

#[tokio::test]
async fn exchange_token_fills_in_optional_fields() {
    let (base, mut rx) =
        mock_server(vec![ok(r#"{"access_token":"glpat-oauth","token_type":"bearer"}"#)]).await;
    let token = oauth::exchange_token_at(&format!("{base}/token"), "uid", "CODE", "VERIFIER").await.unwrap();
    assert_eq!(token.access_token, "glpat-oauth");
    let r = rx.recv().await.unwrap();
    assert_eq!(header(&r, "accept"), "application/json");
    assert_eq!(token.token_type, "bearer");
}

#[tokio::test]
async fn exchange_token_error_shapes() {
    let (base, mut rx) = mock_server(vec![
        // GitHub can report failures as HTTP 200 + {"error": …}.
        ok(r#"{"error":"invalid_grant","error_description":"The code expired"}"#),
        // Proper non-2xx with the JSON error shape.
        ("400 Bad Request", r#"{"error":"invalid_grant"}"#, vec![]),
        // Non-JSON body → BadResponse.
        ok("this is not json"),
        // JSON without access_token → BadResponse.
        ok(r#"{"token_type":"bearer"}"#),
        // Empty token → BadResponse.
        ok(r#"{"access_token":""}"#),
    ])
    .await;
    let url = format!("{base}/token");

    let err = oauth::exchange_token_at(&url, "c", "CODE", "V").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().contains("The code expired"), "{err}");

    let err = oauth::exchange_token_at(&url, "c", "CODE", "V").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
    assert!(err.to_string().contains("invalid_grant"), "{err}");

    let err = oauth::exchange_token_at(&url, "c", "CODE", "V").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::BadResponse(_)), "{err:?}");

    let err = oauth::exchange_token_at(&url, "c", "CODE", "V").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::BadResponse(_)), "{err:?}");

    let err = oauth::exchange_token_at(&url, "c", "CODE", "V").await.unwrap_err();
    assert!(matches!(err, IntegrationsError::BadResponse(_)), "{err:?}");
    // Drain so nothing leaks into the next test's channel.
    for _ in 0..5 {
        rx.recv().await.unwrap();
    }
}

// ---- GitHub device flow ----

fn device(interval: u64, expires_in: u64) -> oauth::DeviceCode {
    oauth::DeviceCode {
        device_code: "DEVICE".into(),
        user_code: "ABCD-1234".into(),
        verification_uri: "https://github.com/login/device".into(),
        expires_in,
        interval,
    }
}

#[tokio::test]
async fn device_code_is_requested_without_a_secret() {
    let (base, mut rx) = mock_server(vec![ok(
        r#"{"device_code":"DEVICE","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#,
    )])
    .await;
    let code = oauth::request_device_code_at(&base, " Iv1.client ").await.unwrap();
    assert_eq!((code.user_code.as_str(), code.expires_in, code.interval), ("ABCD-1234", 900, 5));
    let r = rx.recv().await.unwrap();
    assert_eq!(header(&r, "accept"), "application/json");
    assert_eq!(r.body, "client_id=Iv1.client&scope=repo");
}

#[tokio::test]
async fn device_code_errors_say_what_to_do() {
    let (base, _rx) = mock_server(vec![
        ("404 Not Found", r#"{"error":"Not Found"}"#, vec![]),
        ("400 Bad Request", r#"{"error":"device_flow_disabled","error_description":"nope"}"#, vec![]),
        ok(r#"{"device_code":"only this"}"#),
    ])
    .await;
    for expected in ["does not know this client ID", "Enable Device Flow", "did not send a sign-in code"] {
        let err = oauth::request_device_code_at(&base, "c").await.err().unwrap().to_string();
        assert!(err.contains(expected), "{err}");
    }
    assert!(oauth::request_device_code_at(&base, " ").await.is_err());
}

#[tokio::test]
async fn device_wait_survives_pending_answers_and_hiccups() {
    let (base, mut rx) = mock_server(vec![
        ok(r#"{"error":"authorization_pending"}"#),
        ("502 Bad Gateway", "<html>", vec![]),
        ok(r#"{"error":"slow_down","interval":0}"#),
        ok(r#"{"access_token":"gho_ABC","token_type":"bearer","scope":"repo"}"#),
    ])
    .await;
    let token = oauth::wait_for_device_at(&base, "Iv1.client", &device(0, 20)).await.unwrap();
    assert_eq!(token.access_token, "gho_ABC");
    let r = rx.recv().await.unwrap();
    assert_eq!(
        r.body,
        "client_id=Iv1.client&device_code=DEVICE&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"
    );
}

#[tokio::test]
async fn device_wait_ends_when_declined_or_expired() {
    let (base, _rx) =
        mock_server(vec![ok(r#"{"error":"access_denied"}"#), ok(r#"{"error":"expired_token"}"#)]).await;
    for expected in ["cancelled on GitHub", "expired"] {
        let err = oauth::wait_for_device_at(&base, "c", &device(0, 20)).await.unwrap_err().to_string();
        assert!(err.contains(expected), "{err}");
    }
    let err = oauth::wait_for_device_at(&base, "c", &device(60, 0)).await.unwrap_err().to_string();
    assert!(err.contains("expired"), "{err}");
}

// ---- GitLab auth-header heuristic ----

#[tokio::test]
async fn gitlab_pat_goes_as_private_token_header() {
    let (base, mut rx) = mock_server(vec![ok(r#"{"username":"octo","avatar_url":null}"#)]).await;
    let a = GitLabAdapter::with_base_url(&base, "glpat-SECRETTOKEN").unwrap();
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    let r = rx.recv().await.unwrap();
    assert_eq!(header(&r, "private-token"), "glpat-SECRETTOKEN");
    assert!(header(&r, "authorization").is_empty(), "{:?}", r.headers);
}

#[tokio::test]
async fn gitlab_oauth_token_goes_as_bearer_header() {
    // OAuth access tokens are opaque (no glpat- prefix) → Bearer.
    let (base, mut rx) = mock_server(vec![ok(r#"{"username":"octo","avatar_url":null}"#)]).await;
    let a = GitLabAdapter::with_base_url(&base, "gloas-OPAQUEOAUTH").unwrap();
    let u = a.whoami().await.unwrap();
    assert_eq!(u.login, "octo");
    let r = rx.recv().await.unwrap();
    assert_eq!(header(&r, "authorization"), "Bearer gloas-OPAQUEOAUTH");
    assert!(header(&r, "private-token").is_empty(), "{:?}", r.headers);
}
