//! GitGud AI subsystem (Phase 3 part 5).
//!
//! BYOK: the app resolves provider config (gud-store settings.toml) and
//! the API key (OS credential store), gathers git context (gud-git), and
//! calls into this pure crate — prompts + one OpenAI-compatible
//! chat-completions client that covers OpenAI, Azure, Ollama, LM Studio,
//! OpenRouter, vLLM and any user `base_url`. No account login required
//! (GitGud differentiator); no telemetry.

pub mod client;
mod conflicts;
pub mod prompts;

use gud_http as http;

pub use client::{complete, completions_url, AiError, ChatMessage};
pub use conflicts::{
    read_answers, solve_conflicts_prompt, what_fits, Answer, Conflict, AROUND, MAX_QUESTION,
};
pub use prompts::{
    clean_commit_message, clean_pull_request, commit_message_prompt, explain_changes_prompt,
    pull_request_prompt, recompose_prompt, CommitContext, PullRequestContext, MAX_DIFF_BYTES, PROMPT_VERSION,
};
