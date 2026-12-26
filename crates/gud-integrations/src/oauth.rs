//! OAuth 2.0 browser sign-in for GitHub and GitLab, without a client secret:
//! an app on someone's PC cannot keep one.
//!
//! - GitLab: PKCE with an S256 challenge (RFC 7636), a random `state` against
//!   CSRF (RFC 6749 §10.12) and a loopback redirect on a fixed port.
//! - GitHub: the device flow (RFC 8628). GitHub documents the client secret as
//!   required for the redirect flow, with or without PKCE, but not for this one.
//!
//! Caller owns the async runtime (crate policy): every entry
//! point is async, nothing is spawned here. The loopback listener is a
//! hand-rolled minimal HTTP server on tokio's `TcpListener` — same
//! pattern as the mock harnesses in `tests/`.

use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{snippet, IntegrationsError};
use crate::remote::Provider;

/// Fixed loopback port for the redirect, part of the callback URL the user
/// registers: `http://localhost:8764/callback`.
pub const OAUTH_CALLBACK_PORT: u16 = 8764;

/// Path component of the redirect URI.
pub const OAUTH_CALLBACK_PATH: &str = "/callback";

/// The redirect URI users register in their OAuth app settings (shown
/// in Settings → Integrations so they can copy it).
pub fn redirect_uri() -> String {
    format!("http://localhost:{OAUTH_CALLBACK_PORT}{OAUTH_CALLBACK_PATH}")
}

pub const GITLAB_AUTHORIZE: &str = "https://gitlab.com/oauth/authorize";
pub const GITLAB_TOKEN: &str = "https://gitlab.com/oauth/token";

struct Endpoints {
    authorize: &'static str,
    token: &'static str,
    scope: &'static str,
}

fn endpoints(provider: Provider) -> Result<Endpoints, IntegrationsError> {
    let ep = match provider {
        Provider::GitHub => {
            return Err(IntegrationsError::Config(
                "GitHub signs in with a device code, not a redirect".into(),
            ));
        }
        // `api` subsumes `read_user` (whoami works) and all MR/issue
        // access GitGud uses.
        Provider::GitLab => Endpoints { authorize: GITLAB_AUTHORIZE, token: GITLAB_TOKEN, scope: "api" },
        // Bitbucket OAuth (bitbucket.org/site/oauth2) exists but is
        // deferred —
        // API tokens are the v1 auth path. The error is the
        // user-facing pointer.
        Provider::Bitbucket => {
            return Err(IntegrationsError::Config(
                "Bitbucket sign-in is not wired up yet — use an API token (`gud bitbucket connect <token>`, or Settings → Integrations; create one at id.atlassian.com/manage-profile/security/api-tokens/)".into(),
            ));
        }
        // Azure DevOps OAuth (app.vssps.visualstudio.com/oauth2) exists
        // but is deferred
        // — PATs are the v1 auth path. The error is the user-facing
        // pointer.
        Provider::AzureDevOps => {
            return Err(IntegrationsError::Config(
                "Azure DevOps sign-in is not wired up yet — use a personal access token (`gud azure connect <pat>`, or Settings → Integrations; create one at https://dev.azure.com/{organization}/_users/settings/tokens)".into(),
            ));
        }
        Provider::Codeberg => {
            return Err(IntegrationsError::Config(
                "Codeberg connects with an access token (`gud codeberg connect <token>`, or Settings → Integrations; create one at https://codeberg.org/user/settings/applications)".into(),
            ));
        }
    };
    Ok(ep)
}

/// RFC 7636 §4.1 unreserved characters minus `_` and `~`: exactly 64,
/// so one random byte masked with `0x3F` maps uniformly — zero modulo
/// bias, 6 bits of entropy per character.
const UNRESERVED: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-.";

/// S256 challenge of an arbitrary verifier string. Exposed for tests:
/// the RFC 7636 App. B vector uses characters outside our generator
/// alphabet (the alphabet restriction applies to generation only).
pub fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// PKCE + CSRF material for one sign-in attempt: the verifier stays
/// here until the code exchange, the challenge and state go into the
/// authorize URL.
#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    /// Fresh 64-char verifier (384 bits), its S256 challenge, and a
    /// 32-char state (192 bits).
    pub fn generate() -> Self {
        let verifier = random_string(64);
        let challenge = challenge_for(&verifier);
        let state = random_string(32);
        Self { verifier, challenge, state }
    }
}

fn random_string(len: usize) -> String {
    let mut buf = vec![0u8; len];
    rand::fill(&mut buf);
    buf.iter().map(|b| UNRESERVED[(*b & 0x3F) as usize] as char).collect()
}

/// Percent-encode everything outside the RFC 3986 unreserved set
/// (client IDs are usually alphanumeric, but the redirect URI and
/// scopes must not be guessed at).
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Authorization URL to open in the system browser.
pub fn authorize_url(provider: Provider, client_id: &str, pkce: &Pkce) -> Result<String, IntegrationsError> {
    authorize_url_at(endpoints(provider)?.authorize, provider, client_id, pkce)
}

/// Testable core: explicit page.
pub fn authorize_url_at(
    page: &str,
    provider: Provider,
    client_id: &str,
    pkce: &Pkce,
) -> Result<String, IntegrationsError> {
    if client_id.trim().is_empty() {
        return Err(IntegrationsError::Config("OAuth client_id is empty".into()));
    }
    let ep = endpoints(provider)?;
    Ok(format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        page,
        urlencode(client_id),
        urlencode(&redirect_uri()),
        urlencode(ep.scope),
        urlencode(&pkce.state),
        urlencode(&pkce.challenge),
    ))
}

/// Wait for the browser to hit the loopback callback; returns the
/// authorization code. `expected_state` must match the `state` query
/// parameter exactly (CSRF check — a mismatch is a hard error, not a
/// retry). Requests for other paths (favicon, etc.) get a 404 and the
/// wait continues. A provider error redirect (`?error=…`, e.g. the user
/// clicked "Cancel") surfaces as a `Config` error naming it.
pub async fn wait_for_redirect(
    port: u16,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, IntegrationsError> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.map_err(|e| {
        IntegrationsError::Config(format!(
            "cannot listen on 127.0.0.1:{port} for the sign-in redirect — is another app already using that port? ({e})"
        ))
    })?;
    match tokio::time::timeout(timeout, wait_for_redirect_inner(listener, expected_state)).await {
        Ok(r) => r,
        Err(_) => Err(IntegrationsError::Config(
            "timed out waiting for the browser sign-in to finish — try again and complete it in the browser window".into(),
        )),
    }
}

async fn wait_for_redirect_inner(
    listener: tokio::net::TcpListener,
    expected_state: &str,
) -> Result<String, IntegrationsError> {
    use tokio::io::AsyncReadExt;
    loop {
        let Ok((mut sock, _peer)) = listener.accept().await else { continue };
        // Read the request head (capped at 16 KiB — browsers send small
        // GETs; a flood just gets dropped and the wait continues).
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        let head_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break Some(pos + 4);
            }
            if buf.len() > 16_384 {
                break None;
            }
            match sock.read(&mut tmp).await {
                Ok(0) | Err(_) => break None,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let Some(end) = head_end else { continue };
        let head = String::from_utf8_lossy(&buf[..end]);
        let req_line = head.lines().next().unwrap_or_default();
        let target = req_line.split(' ').nth(1).unwrap_or_default();
        let (path, query) = match target.split_once('?') {
            Some((p, q)) => (p, q),
            None => (target, ""),
        };
        if path != OAUTH_CALLBACK_PATH {
            respond(&mut sock, "404 Not Found", ERROR_PAGE_NOT_FOUND).await;
            continue;
        }
        let mut code: Option<String> = None;
        let mut state: Option<String> = None;
        let mut error: Option<String> = None;
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match percent_decode(k).as_str() {
                "code" => code = Some(percent_decode(v)),
                "state" => state = Some(percent_decode(v)),
                "error" => error = Some(percent_decode(v)),
                _ => {}
            }
        }
        if let Some(err) = error {
            respond(&mut sock, "400 Bad Request", &decline_page(&err)).await;
            return Err(IntegrationsError::Config(format!(
                "the provider did not complete the sign-in: {err}"
            )));
        }
        match (code, state) {
            (Some(c), Some(s)) if s == expected_state => {
                respond(&mut sock, "200 OK", OK_PAGE).await;
                return Ok(c);
            }
            (Some(_), Some(_)) => {
                respond(&mut sock, "400 Bad Request", &mismatch_page()).await;
                return Err(IntegrationsError::Config(
                    "sign-in state mismatch — the browser request did not match this app's sign-in attempt; start it again".into(),
                ));
            }
            _ => {
                respond(&mut sock, "400 Bad Request", ERROR_PAGE_NOT_FOUND).await;
            }
        }
    }
}

const OK_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>GitGud</title></head><body style=\"font-family:sans-serif;padding:2rem\"><h2>Sign-in complete</h2><p>You can close this tab and return to GitGud.</p></body></html>";
const ERROR_PAGE_NOT_FOUND: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>GitGud</title></head><body style=\"font-family:sans-serif;padding:2rem\"><h2>Not found</h2></body></html>";

fn decline_page(error: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>GitGud</title></head><body style=\"font-family:sans-serif;padding:2rem\"><h2>Sign-in not completed</h2><p>The provider returned: {}. You can close this tab.</p></body></html>",
        error.replace('<', "&lt;").replace('>', "&gt;")
    )
}

fn mismatch_page() -> String {
    "<!doctype html><html><head><meta charset=\"utf-8\"><title>GitGud</title></head><body style=\"font-family:sans-serif;padding:2rem\"><h2>Sign-in failed</h2><p>The state check failed — start the sign-in again from GitGud.</p></body></html>".to_string()
}

async fn respond(sock: &mut tokio::net::TcpStream, status: &str, html: &str) {
    use tokio::io::AsyncWriteExt;
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

/// Percent-decode a query-string value (`%XX` only; `+` stays literal —
/// redirect queries are RFC 3986, not form-encoded).
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            match u8::from_str_radix(hex, 16) {
                Ok(b) => {
                    out.push(b);
                    i += 3;
                }
                Err(_) => {
                    out.push(b'%');
                    i += 1;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Access token from the token endpoint. `token_type`/`scope` are kept
/// for diagnostics; GitGud only stores `access_token`.
#[derive(Debug, Clone, Deserialize)]
pub struct OAuthToken {
    pub access_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub scope: Option<String>,
}

/// Exchange an authorization code for an access token (provider's
/// real endpoints).
pub async fn exchange_token(
    provider: Provider,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> Result<OAuthToken, IntegrationsError> {
    let ep = endpoints(provider)?;
    exchange_token_at(ep.token, client_id, code, verifier).await
}

/// Testable core: explicit token endpoint.
pub async fn exchange_token_at(
    token_url: &str,
    client_id: &str,
    code: &str,
    verifier: &str,
) -> Result<OAuthToken, IntegrationsError> {
    let ru = redirect_uri();
    let form = [
        ("client_id", client_id),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", ru.as_str()),
        ("grant_type", "authorization_code"),
    ];
    let (status, body) = post_form(token_url, &form).await?;
    let secrets = [code, verifier];
    if !(200..300).contains(&status) {
        return Err(token_error(status, &body, &secrets));
    }
    let v = json_body(status, &body)?;
    // Failures can arrive as HTTP 200 with {"error": …}.
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        let desc = v.get("error_description").and_then(|e| e.as_str()).unwrap_or(err);
        return Err(IntegrationsError::Config(format!("sign-in failed: {}", snippet(desc, &secrets))));
    }
    access_token(v)
}

/// POST a form, ask for JSON (GitHub answers form-encoded otherwise) and
/// return the status and body. Encoded by hand: reqwest's `.form()` needs a
/// feature the workspace doesn't enable.
async fn post_form(url: &str, form: &[(&str, &str)]) -> Result<(u16, String), IntegrationsError> {
    let body =
        form.iter().map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v))).collect::<Vec<_>>().join("&");
    let resp = crate::http::client(Duration::from_secs(30))?
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await?;
    let status = resp.status().as_u16();
    Ok((status, resp.text().await.unwrap_or_default()))
}

fn json_body(status: u16, body: &str) -> Result<Value, IntegrationsError> {
    serde_json::from_str(body).map_err(|_| {
        IntegrationsError::BadResponse(format!("token endpoint returned non-JSON (HTTP {status})"))
    })
}

fn access_token(v: Value) -> Result<OAuthToken, IntegrationsError> {
    let token: OAuthToken = serde_json::from_value(v)
        .map_err(|_| IntegrationsError::BadResponse("token endpoint response has no access_token".into()))?;
    if token.access_token.trim().is_empty() {
        return Err(IntegrationsError::BadResponse("token endpoint returned an empty access_token".into()));
    }
    Ok(token)
}

// ---- GitHub device flow ----

pub const GITHUB_DEVICE_CODE: &str = "https://github.com/login/device/code";
pub const GITHUB_TOKEN: &str = "https://github.com/login/oauth/access_token";
/// Private repositories, pull requests and issues. Nothing GitGud does needs
/// `read:org`.
const GITHUB_SCOPE: &str = "repo";

/// A pending GitHub sign-in: the user types `user_code` at `verification_uri`.
#[derive(Clone, Deserialize)]
pub struct DeviceCode {
    /// Collects the token once the user approves, so treat it as a secret.
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
}

fn default_interval() -> u64 {
    5
}

pub async fn request_device_code(client_id: &str) -> Result<DeviceCode, IntegrationsError> {
    request_device_code_at(GITHUB_DEVICE_CODE, client_id).await
}

/// Testable core: explicit endpoint.
pub async fn request_device_code_at(url: &str, client_id: &str) -> Result<DeviceCode, IntegrationsError> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(IntegrationsError::Config("OAuth client_id is empty".into()));
    }
    let (status, body) = post_form(url, &[("client_id", client_id), ("scope", GITHUB_SCOPE)]).await?;
    // GitHub answers a bare 404 for a client ID it does not know.
    if status == 404 {
        return Err(IntegrationsError::Config(
            "GitHub does not know this client ID. Copy it again from your OAuth app's page on GitHub.".into(),
        ));
    }
    let parsed = serde_json::from_str::<Value>(&body).ok();
    if let Some(error) = parsed.as_ref().and_then(|v| v.get("error")).and_then(Value::as_str) {
        return Err(device_error(error, parsed.as_ref(), &[]));
    }
    if !(200..300).contains(&status) {
        return Err(token_error(status, &body, &[]));
    }
    serde_json::from_value(json_body(status, &body)?)
        .map_err(|_| IntegrationsError::BadResponse("GitHub did not send a sign-in code".into()))
}

/// Wait until the user approves, declines, or the code expires.
pub async fn wait_for_device(client_id: &str, code: &DeviceCode) -> Result<OAuthToken, IntegrationsError> {
    wait_for_device_at(GITHUB_TOKEN, client_id, code).await
}

/// Testable core: explicit endpoint.
pub async fn wait_for_device_at(
    url: &str,
    client_id: &str,
    code: &DeviceCode,
) -> Result<OAuthToken, IntegrationsError> {
    let form = [
        ("client_id", client_id.trim()),
        ("device_code", code.device_code.as_str()),
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ];
    let secrets = [code.device_code.as_str()];
    let poll = async {
        let mut interval = code.interval;
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            // The user may be away for minutes: one lost request or a server
            // hiccup is no reason to make them start over.
            let (status, body) = match post_form(url, &form).await {
                Ok((status, _)) if status >= 500 => continue,
                Ok(answer) => answer,
                // This would be the same each time.
                Err(error @ IntegrationsError::Elsewhere(_)) => return Err(error),
                Err(_) => continue,
            };
            let parsed = serde_json::from_str::<Value>(&body).ok();
            match parsed.as_ref().and_then(|v| v.get("error")).and_then(Value::as_str) {
                Some("authorization_pending") => {}
                Some("slow_down") => {
                    let asked = parsed.as_ref().and_then(|v| v.get("interval")).and_then(Value::as_u64);
                    interval = asked.unwrap_or(interval + 5);
                }
                Some(error) => return Err(device_error(error, parsed.as_ref(), &secrets)),
                None if !(200..300).contains(&status) => return Err(token_error(status, &body, &secrets)),
                None => return access_token(json_body(status, &body)?),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(code.expires_in), poll)
        .await
        .unwrap_or_else(|_| Err(device_error("expired_token", None, &[])))
}

fn device_error(error: &str, body: Option<&Value>, secrets: &[&str]) -> IntegrationsError {
    IntegrationsError::Config(match error {
        "device_flow_disabled" => {
            "Device flow is off for this OAuth app. On GitHub, open the app's settings, tick \"Enable Device Flow\", save, and try again.".into()
        }
        "access_denied" => "The sign-in was cancelled on GitHub.".into(),
        "expired_token" => "The code expired before the sign-in was finished. Try again to get a new one.".into(),
        "incorrect_client_credentials" => {
            "GitHub does not accept this client ID. Copy it again from your OAuth app's page on GitHub.".into()
        }
        other => {
            let detail = body.and_then(|v| v.get("error_description")).and_then(Value::as_str).unwrap_or(other);
            format!("sign-in failed: {}", snippet(detail, secrets))
        }
    })
}

/// Non-2xx from a token endpoint: prefer the JSON error shape (both
/// providers use `{error, error_description}`), fall back to the
/// truncated body.
fn token_error(status: u16, body: &str, secrets: &[&str]) -> IntegrationsError {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(desc) = v.get("error_description").and_then(|e| e.as_str()) {
            return IntegrationsError::Config(format!(
                "sign-in failed ({status}): {}",
                snippet(desc, secrets)
            ));
        }
        if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
            return IntegrationsError::Config(format!(
                "sign-in failed ({status}): {}",
                snippet(err, secrets)
            ));
        }
    }
    IntegrationsError::Http { status, body: snippet(body, secrets) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7636 App. B: the canonical verifier/challenge pair.
    #[test]
    fn rfc7636_app_b_vector() {
        assert_eq!(
            challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn pkce_generate_shape() {
        let a = Pkce::generate();
        let b = Pkce::generate();
        assert_eq!(a.verifier.len(), 64);
        assert_eq!(a.state.len(), 32);
        assert!(a.verifier.chars().all(|c| UNRESERVED.contains(&(c as u8))));
        assert!(a.state.chars().all(|c| UNRESERVED.contains(&(c as u8))));
        // Challenge is the S256 of the verifier, base64url-no-pad.
        assert_eq!(a.challenge, challenge_for(&a.verifier));
        assert!(!a.challenge.contains('=') && !a.challenge.contains('+') && !a.challenge.contains('/'));
        // Fresh material every call.
        assert_ne!(a.verifier, b.verifier);
        assert_ne!(a.state, b.state);
    }

    fn fixed_pkce() -> Pkce {
        Pkce { verifier: "V".into(), challenge: "C".into(), state: "S".into() }
    }

    #[test]
    fn github_never_uses_the_redirect_flow() {
        let err = authorize_url(Provider::GitHub, "Iv1.abc", &fixed_pkce()).unwrap_err();
        assert!(err.to_string().contains("device code"), "{err}");
    }

    #[test]
    fn authorize_url_golden_gitlab() {
        let url = authorize_url(Provider::GitLab, "abc-123", &fixed_pkce()).unwrap();
        assert_eq!(
            url,
            "https://gitlab.com/oauth/authorize?response_type=code&client_id=abc-123\
             &redirect_uri=http%3A%2F%2Flocalhost%3A8764%2Fcallback&scope=api&state=S\
             &code_challenge=C&code_challenge_method=S256"
        );
    }

    #[test]
    fn authorize_url_rejects_empty_client_id() {
        let err = authorize_url(Provider::GitLab, "  ", &fixed_pkce()).unwrap_err();
        assert!(err.to_string().contains("client_id"));
    }

    #[test]
    fn authorize_url_rejects_bitbucket_with_a_pointer_to_tokens() {
        // OAuth deferred: the error must
        // point at the token path, not a generic failure.
        let err = authorize_url(Provider::Bitbucket, "abc-123", &fixed_pkce()).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
        assert!(msg.contains("API token"), "{msg}");
        assert!(msg.contains("api-tokens"), "{msg}");
    }

    #[test]
    fn authorize_url_rejects_azure_with_pat_pointer() {
        // OAuth deferred: the error must
        // point at the PAT path, not a generic failure.
        let err = authorize_url(Provider::AzureDevOps, "abc-123", &fixed_pkce()).unwrap_err();
        let msg = err.to_string();
        assert!(matches!(err, IntegrationsError::Config(_)), "{err:?}");
        assert!(msg.contains("personal access token"), "{msg}");
        assert!(msg.contains("_users/settings/tokens"), "{msg}");
    }

    #[test]
    fn urlencode_keeps_unreserved() {
        assert_eq!(urlencode("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(urlencode(":"), "%3A");
        assert_eq!(urlencode("/ "), "%2F%20");
    }

    #[test]
    fn percent_decode_basics() {
        assert_eq!(percent_decode("abc"), "abc");
        assert_eq!(percent_decode("a%2Fb"), "a/b");
        assert_eq!(percent_decode("100%"), "100%"); // truncated escape stays literal
        assert_eq!(percent_decode("a%zzb"), "a%zzb"); // invalid hex stays literal
        assert_eq!(percent_decode("a+b"), "a+b"); // RFC 3986: + is literal in queries
    }

    #[test]
    fn redirect_uri_matches_registered_convention() {
        assert_eq!(redirect_uri(), "http://localhost:8764/callback");
    }
}
