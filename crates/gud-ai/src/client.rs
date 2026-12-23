//! OpenAI-compatible chat-completions client.
//!
//! One adapter covers every provider that speaks the OpenAI wire format
//! (OpenAI, Azure OpenAI, Ollama `/v1`, LM Studio, OpenRouter, vLLM,
//! llama.cpp server). v1 is request/response; streaming (SSE) is later
//! polish. The caller owns the async runtime — this crate never spawns
//! or blocks on one.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 120s covers slow local models (cold load, CPU-only inference).
const TIMEOUT: Duration = Duration::from_secs(120);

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
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    /// Misconfiguration (empty base_url etc.) — user-fixable.
    #[error("{0}")]
    Config(String),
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
    let url = completions_url(base_url)?;
    let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
    let mut req =
        client.post(&url).json(&ChatRequest { model, messages, temperature: TEMPERATURE, stream: false });
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(AiError::Http { status: status.as_u16(), body: text.chars().take(300).collect() });
    }
    let parsed: ChatResponse = serde_json::from_str(&text)
        .map_err(|e| AiError::BadResponse(format!("{e}: {}", text.chars().take(200).collect::<String>())))?;
    parsed
        .choices
        .first()
        .map(|c| c.message.content.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AiError::BadResponse("response contained no choices".into()))
}
