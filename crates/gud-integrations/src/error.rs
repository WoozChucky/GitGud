//! Error normalization layer: every provider failure maps into one enum so the UI can act on variants instead of parsing strings.
//!
//! Rule: error text NEVER contains the auth token. Nothing needs
//! redacting later, because it is never put here.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum IntegrationsError {
    /// 401 / 403-without-rate-limit: token missing, expired, or scopes
    /// insufficient. User-fixable (re-enter the PAT).
    #[error("authentication failed ({status}): check your access token")]
    Auth { status: u16 },
    /// 429, or 403 with `x-ratelimit-remaining: 0`. `reset` is the raw
    /// provider reset marker when present (GitHub: unix seconds).
    #[error("rate limited by the provider{}", .reset.as_deref().map(|r| format!(" (resets at {r})")).unwrap_or_default())]
    RateLimited { reset: Option<String> },
    /// 404: repo/PR/issue not found (or the token cannot see it).
    #[error("not found: {what}")]
    NotFound { what: String },
    /// Merge refused because the PR is not mergeable (GitHub 405).
    #[error("pull request is not mergeable")]
    NotMergeable,
    /// The pull request has other commits than the ones that were seen.
    #[error("the pull request has new commits")]
    NewCommits,
    /// Any other non-2xx; body snippet truncated to keep messages short
    /// (and token-free — providers echo requests, never tokens).
    #[error("provider error {status}: {body}")]
    Http { status: u16, body: String },
    /// 2xx but the body was not the expected JSON shape.
    #[error("bad response: {0}")]
    BadResponse(String),
    /// No answer, or only a part of one. `host` is the server it was about.
    #[error("network error: {}", network_failure(host.as_deref(), source))]
    Network { host: Option<String>, source: reqwest::Error },
    /// Misconfiguration (empty token/base_url etc.) — user-fixable.
    #[error("{0}")]
    Config(String),
    /// The provider has no equivalent for the operation (trait-default
    /// adapter methods) — not a user error, a capability gap.
    #[error("{0} is not supported for this provider")]
    Unsupported(String),
}

/// Keeps only the host of the address, which reqwest would print in full:
/// Trello's carries the key and the token.
impl From<reqwest::Error> for IntegrationsError {
    fn from(error: reqwest::Error) -> Self {
        Self::Network { host: error.url().and_then(host_of), source: error.without_url() }
    }
}

/// The host of an address, with its port unless that is the usual one.
fn host_of(address: &reqwest::Url) -> Option<String> {
    let host = address.host_str()?;
    Some(match address.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

fn network_failure(host: Option<&str>, error: &reqwest::Error) -> String {
    // Without an address nothing was sent yet.
    let Some(host) = host else { return error.to_string() };
    if error.is_timeout() {
        format!("{host} did not answer in time")
    } else if error.is_connect() {
        format!("{host} could not be reached")
    } else {
        format!("the connection to {host} failed: {error}")
    }
}

/// A provider's error body for display: its own message where one can be
/// found, else the body itself, in either case at most 300 characters.
pub(crate) fn snippet(body: &str) -> String {
    let message = serde_json::from_str(body).ok().and_then(|answer| message_in(&answer));
    message.as_deref().unwrap_or(body).chars().take(300).collect()
}

/// GitHub explains itself in `errors`, GitLab in a `message` that may be a list
/// or an object of lists, Bitbucket in `error.message`, Jira in `errorMessages`
/// and in `errors` by field, the others in `message`.
fn message_in(answer: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    fn texts(value: &Value) -> Vec<String> {
        match value {
            Value::String(text) if !text.trim().is_empty() => vec![text.clone()],
            Value::Array(items) => items.iter().flat_map(texts).collect(),
            Value::Object(fields) => match fields.get("message") {
                Some(message) => texts(message),
                None => fields
                    .iter()
                    .flat_map(|(name, value)| {
                        texts(value).into_iter().map(move |text| format!("{name} {text}"))
                    })
                    .collect(),
            },
            _ => Vec::new(),
        }
    }
    let detailed = answer["errors"].as_array().map(|errors| {
        errors
            .iter()
            .filter_map(|error| error["message"].as_str().or(error.as_str()))
            .map(String::from)
            .collect::<Vec<_>>()
    });
    let sentences = [&answer["errorMessages"], &answer["errors"]].into_iter().flat_map(|part| match part {
        Value::Object(fields) => fields.values().flat_map(texts).collect(),
        Value::Array(_) => texts(part),
        _ => Vec::new(),
    });
    let of_jira = if answer["errorMessages"].is_array() { sentences.collect() } else { Vec::new() };
    [detailed.unwrap_or_default(), of_jira, texts(&answer["message"]), texts(&answer["error"])]
        .into_iter()
        .find(|found| !found.is_empty())
        .map(|found| found.join("; "))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::net::TcpListener;

    use super::{host_of, snippet, IntegrationsError};

    #[test]
    fn a_host_is_named_without_anything_secret() {
        for (address, host) in [
            ("https://user:secret@git.example.com/api?token=secret#secret", "git.example.com"),
            ("https://git.example.com:443/", "git.example.com"),
            ("http://git.example.com:3000/api", "git.example.com:3000"),
            ("http://[::1]:3000/api", "[::1]:3000"),
        ] {
            assert_eq!(host_of(&reqwest::Url::parse(address).unwrap()).as_deref(), Some(host));
        }
    }

    #[tokio::test]
    async fn network_errors_say_what_happened() {
        async fn error(server: TcpListener, answers: bool) -> String {
            let host = server.local_addr().unwrap();
            #[allow(clippy::disallowed_methods)] // its server is the one here
            let client =
                reqwest::Client::builder().no_proxy().timeout(Duration::from_millis(500)).build().unwrap();
            let request = client.get(format!("http://me:SECRET@{host}/SECRET?token=SECRET")).send();
            let hang_up = async {
                if answers {
                    drop(server.accept().await.unwrap());
                }
                std::future::pending::<()>().await
            };
            let error: IntegrationsError = tokio::select! {
                answer = request => answer.unwrap_err().into(),
                () = hang_up => unreachable!(),
            };
            assert!(!format!("{error:?}").contains("SECRET"), "{error:?}");
            error.to_string().replace(&host.to_string(), "HOST")
        }
        let server = || TcpListener::bind("127.0.0.1:0");
        assert_eq!(error(server().await.unwrap(), false).await, "network error: HOST did not answer in time");
        assert_eq!(
            error(server().await.unwrap(), true).await,
            "network error: the connection to HOST failed: error sending request"
        );
    }

    #[test]
    fn errors_are_shown_in_the_words_of_the_provider() {
        for (body, shown) in [
            (
                r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","code":"custom","message":"A pull request already exists for o:b."}]}"#,
                "A pull request already exists for o:b.",
            ),
            (
                r#"{"message":"Validation Failed","errors":[{"field":"base","code":"invalid"}]}"#,
                "Validation Failed",
            ),
            (
                r#"{"message":["Another open merge request already exists"]}"#,
                "Another open merge request already exists",
            ),
            (r#"{"message":{"title":["is too long"]}}"#, "title is too long"),
            (
                r#"{"type":"error","error":{"message":"There are no changes to be pulled"}}"#,
                "There are no changes to be pulled",
            ),
            (
                r#"{"errorMessages":["It appears that you don't have permission."],"errors":{}}"#,
                "It appears that you don't have permission.",
            ),
            (
                r#"{"errorMessages":[],"errors":{"resolution":"Resolution is required."}}"#,
                "Resolution is required.",
            ),
            (r#"{"count":1}"#, r#"{"count":1}"#),
            ("<html>", "<html>"),
        ] {
            assert_eq!(snippet(body), shown);
        }
    }
}
