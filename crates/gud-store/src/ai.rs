//! AI subsystem config (Phase 3 part 5).
//!
//! BYOK provider registry: one OpenAI-compatible client covers OpenAI,
//! Azure, Ollama, LM Studio, OpenRouter, vLLM and any user `base_url`.
//! Config lives in settings.toml; API keys live in the OS credential
//! store (credentials.rs, namespace `ai:<name>`) — never in the toml.

use serde::{Deserialize, Serialize};

use crate::credentials::is_same_name;

/// A configured provider. `base_url` is the API root WITHOUT a trailing
/// slash (client appends `/chat/completions`), e.g.
/// `https://api.openai.com/v1` or `http://localhost:11434/v1`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderConfig {
    /// Unique provider name (also the keyring address suffix).
    pub name: String,
    pub base_url: String,
    /// Model ids offered for this provider (UI dropdown source).
    pub models: Vec<String>,
    pub default_model: Option<String>,
}

/// The `ai` section of Settings. Serde-default so settings.toml files
/// written before this section existed still load.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AiSettings {
    pub providers: Vec<ProviderConfig>,
    /// Active provider name (None = AI disabled).
    pub active: Option<String>,
    /// Free-form user instructions appended to every system prompt.
    pub user_instructions: String,
    /// Per-task model overrides; None = provider default.
    pub commit_message_model: Option<String>,
    pub explain_model: Option<String>,
}

impl AiSettings {
    pub fn provider(&self, name: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|p| p.name == name)
    }

    /// Another provider whose key is the same entry in Windows, because the names
    /// differ only in capital letters.
    pub fn twin(&self, name: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|p| p.name != name && is_same_name(&p.name, name))
    }

    /// Upsert a provider by name (replaces on collision).
    pub fn upsert_provider(&mut self, cfg: ProviderConfig) {
        match self.providers.iter().position(|p| p.name == cfg.name) {
            Some(i) => self.providers[i] = cfg,
            None => self.providers.push(cfg),
        }
    }

    /// Remove a provider; clear active/task references pointing at it.
    pub fn remove_provider(&mut self, name: &str) {
        self.providers.retain(|p| p.name != name);
        if self.active.as_deref() == Some(name) {
            self.active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_file_without_ai_still_loads() {
        // A settings.toml written before part 5 has no [ai] table.
        let text = "repo_roots = []\nrecent_repos = []\ndiscover_depth = 4\n";
        #[derive(Deserialize, Default)]
        struct Partial {
            #[serde(default)]
            ai: AiSettings,
        }
        let p: Partial = toml::from_str(text).unwrap();
        assert!(p.ai.providers.is_empty());
        assert_eq!(p.ai.active, None);
    }

    #[test]
    fn upsert_and_remove_cascade() {
        let mut ai = AiSettings::default();
        ai.upsert_provider(ProviderConfig {
            name: "ollama".into(),
            base_url: "http://localhost:11434/v1".into(),
            models: vec!["qwen3".into()],
            default_model: Some("qwen3".into()),
        });
        ai.active = Some("ollama".into());
        // Upsert replaces by name, keeps order.
        ai.upsert_provider(ProviderConfig {
            name: "ollama".into(),
            base_url: "http://localhost:11434/v1".into(),
            models: vec!["qwen3".into(), "llama3".into()],
            default_model: None,
        });
        assert_eq!(ai.providers.len(), 1);
        assert_eq!(ai.providers[0].models.len(), 2);
        // Remove clears the dangling active reference.
        ai.remove_provider("ollama");
        assert!(ai.providers.is_empty());
        assert_eq!(ai.active, None);
    }
}
