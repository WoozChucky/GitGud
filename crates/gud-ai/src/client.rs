//! OpenAI-compatible chat-completions client.
//!
//! One adapter covers every provider that speaks the OpenAI wire format
//! (OpenAI, Azure OpenAI, Ollama `/v1`, LM Studio, OpenRouter, vLLM,
//! llama.cpp server). v1 is request/response; streaming (SSE) is later
//! polish. The caller owns the async runtime — this crate never spawns
//! or blocks on one.

use std::time::Duration;

use gud_http::{failure, without, Elsewhere};
use serde::{Deserialize, Serialize};

/// 120s covers slow local models (cold load, CPU-only inference).
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// The longest text that is taken, in bytes. What GitGud asks for has a few
/// thousand, and more than this would only fill the window.
pub const MAX_ANSWER: usize = 256 * 1024;

/// The same for all that comes: some models send their thoughts too.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// Low temperature: commit messages and explanations should be
/// deterministic, not creative.
const TEMPERATURE: f32 = 0.2;

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// Provider answered non-2xx; body snippet included (truncated).
    #[error("provider error {status}: {body}")]
    Http { status: u16, body: String },
    /// 2xx but the body was not a parseable chat completion.
    #[error("bad response: {0}")]
    BadResponse(String),
    /// No answer, or only a part of one.
    #[error("network error: {0}")]
    Network(String),
    #[error("the AI has not answered within {} seconds", .0.as_secs())]
    TooSlow(Duration),
    #[error("the answer of the AI is too long")]
    TooLong,
    /// The server sent the request on to another one, which gets nothing.
    #[error("{0}")]
    Elsewhere(Elsewhere),
    /// Misconfiguration (empty base_url etc.) — user-fixable.
    #[error("{0}")]
    Config(String),
}

impl From<reqwest::Error> for AiError {
    fn from(error: reqwest::Error) -> Self {
        match Elsewhere::of(&error) {
            Some(elsewhere) => Self::Elsewhere(elsewhere.clone()),
            None => Self::Network(failure(error)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: "system".into(), content: content.into() }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user".into(), content: content.into() }
    }
}

#[derive(Debug, Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    temperature: f32,
    stream: bool,
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Debug, Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

/// Join a provider `base_url` (API root, trailing slash optional) with
/// the chat-completions path.
pub fn completions_url(base_url: &str) -> Result<String, AiError> {
    let base = base_url.trim_end_matches('/');
    if base.is_empty() {
        return Err(AiError::Config("AI base_url is empty".into()));
    }
    Ok(format!("{base}/chat/completions"))
}

/// Send one chat-completion request; returns the trimmed assistant
/// message content. `api_key` may be None (keyless local providers).
pub async fn complete(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
) -> Result<String, AiError> {
    complete_within(TIMEOUT, base_url, api_key, model, messages).await
}

/// The same with another patience.
pub async fn complete_within(
    limit: Duration,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
) -> Result<String, AiError> {
    let slow = |error: reqwest::Error| match error.is_timeout() {
        true => AiError::TooSlow(limit),
        false => error.into(),
    };
    let url = completions_url(base_url)?;
    let client = crate::http::client(limit)?;
    let mut req =
        client.post(&url).json(&ChatRequest { model, messages, temperature: TEMPERATURE, stream: false });
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let mut resp = req.send().await.map_err(slow)?;
    let status = resp.status();
    let mut body = Vec::new();
    while let Some(part) = resp.chunk().await.map_err(slow)? {
        if body.len() + part.len() > MAX_BODY {
            return Err(AiError::TooLong);
        }
        body.extend_from_slice(&part);
    }
    let text = String::from_utf8_lossy(&body);
    // Cut first, and the start of the key would stay.
    let shown = |text: &str, most: usize| -> String {
        without(text, &[api_key.unwrap_or_default()]).chars().take(most).collect()
    };
    if !status.is_success() {
        return Err(AiError::Http { status: status.as_u16(), body: shown(&text, 300) });
    }
    let parsed: ChatResponse = serde_json::from_str(&text).map_err(|e| {
        AiError::BadResponse(format!("{}: {}", shown(&e.to_string(), 300), shown(&text, 200)))
    })?;
    let answer = parsed.choices.first().map(|c| c.message.content.trim()).filter(|s| !s.is_empty());
    match answer {
        Some(answer) if answer.len() > MAX_ANSWER => Err(AiError::TooLong),
        Some(answer) => Ok(answer.to_string()),
        None => Err(AiError::BadResponse("response contained no choices".into())),
    }
}
