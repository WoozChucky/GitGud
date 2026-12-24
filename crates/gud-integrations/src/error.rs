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
    /// Any other non-2xx; body snippet truncated to keep messages short
    /// (and token-free — providers echo requests, never tokens).
    #[error("provider error {status}: {body}")]
    Http { status: u16, body: String },
    /// 2xx but the body was not the expected JSON shape.
    #[error("bad response: {0}")]
    BadResponse(String),
    #[error("network error: {0}")]
    Network(#[source] reqwest::Error),
    /// Misconfiguration (empty token/base_url etc.) — user-fixable.
    #[error("{0}")]
    Config(String),
    /// The provider has no equivalent for the operation (trait-default
    /// adapter methods) — not a user error, a capability gap.
    #[error("{0} is not supported for this provider")]
    Unsupported(String),
}

/// Drops the address, which reqwest would print: Trello's carries the key and
/// the token.
impl From<reqwest::Error> for IntegrationsError {
    fn from(error: reqwest::Error) -> Self {
        Self::Network(error.without_url())
    }
}

/// A provider's error body for display: its own message where one can be
/// found, else the body itself, in either case at most 300 characters.
pub(crate) fn snippet(body: &str) -> String {
    let message = serde_json::from_str(body).ok().and_then(|answer| message_in(&answer));
    message.as_deref().unwrap_or(body).chars().take(300).collect()
}

/// GitHub explains itself in `errors`, GitLab in a `message` that may be a list
/// or an object of lists, Bitbucket in `error.message`, the others in `message`.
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
    [detailed.unwrap_or_default(), texts(&answer["message"]), texts(&answer["error"])]
        .into_iter()
        .find(|found| !found.is_empty())
        .map(|found| found.join("; "))
}

#[cfg(test)]
mod tests {
    use super::snippet;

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
            (r#"{"count":1}"#, r#"{"count":1}"#),
            ("<html>", "<html>"),
        ] {
            assert_eq!(snippet(body), shown);
        }
    }
}
