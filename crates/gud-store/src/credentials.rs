//! Persistent credential storage — OS credential store (Phase 2:
//! gud-store owns settings + keyring).
//!
//! Windows: Credential Manager, macOS: Keychain, *nix: Secret Service
//! (via the `keyring` crate's `v1` all-in-one API).
//!
//! Entries are addressed by `(kind, target)`:
//! - `kind` is the askpass wire code — `"u"` username, `"pw"` password,
//!   `"p"` passphrase (gud-ipc `PromptKind`).
//! - `target` is the URL or SSH key path from the prompt
//!   (`AskPassRequest.url_or_key`).
//!
//! The secret is stored as the entry password. GPG/signing passphrases
//! without a target are never persisted (askpass sends no target for the
//! GPG-proxy path), so signing keys stay session-only.
//!
//! Every profile has a [`Vault`] of its own. The default profile keeps the
//! plain entry names; the others prefix them with the profile id. A vault
//! never looks into another one: a token stored for work must not be used
//! from the personal profile, not even as a fallback.

use keyring::v1::{Entry, Result as KeyringResult};

use crate::profiles::DEFAULT_PROFILE;

/// Service name visible in the OS credential store (Credential Manager
/// "Generic Credential" entries).
pub const SERVICE: &str = "GitGud";

/// Integrations that store a token, by provider id.
pub const PROVIDERS: [&str; 7] =
    ["github", "gitlab", "bitbucket", "azure-devops", "codeberg", "jira", "trello"];

/// Kinds outside the askpass wire codes (`u`/`pw`/`p`): API keys of AI
/// providers (target = provider name) and integration tokens (target =
/// provider id). Neither ever touches a settings file.
const AI: &str = "ai";
const INTEGRATION: &str = "int";

/// One profile's secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vault {
    profile: String,
}

impl Vault {
    pub fn new(profile: &str) -> Self {
        Self { profile: profile.to_string() }
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    fn name(&self, kind: &str, target: &str) -> String {
        if self.profile == DEFAULT_PROFILE {
            format!("{kind}:{target}")
        } else {
            format!("{}/{kind}:{target}", self.profile)
        }
    }

    fn entry(&self, kind: &str, target: &str) -> KeyringResult<Entry> {
        Entry::new(SERVICE, &self.name(kind, target))
    }

    /// Look up a stored credential. `None` when absent (the caller should
    /// prompt); store errors also yield `None` so a broken keyring degrades
    /// to "ask the user" instead of failing the git operation.
    pub fn get(&self, kind: &str, target: &str) -> Option<String> {
        self.entry(kind, target).ok()?.get_password().ok()
    }

    /// Store (or replace) a credential.
    pub fn set(&self, kind: &str, target: &str, secret: &str) -> KeyringResult<()> {
        self.entry(kind, target)?.set_password(secret)
    }

    /// Remove a stored credential (escape hatch for wrong/stale secrets).
    pub fn delete(&self, kind: &str, target: &str) -> KeyringResult<()> {
        self.entry(kind, target)?.delete_credential()
    }

    /// An AI provider's API key; `None` when absent (Ollama, LM Studio and
    /// other local providers legitimately have none).
    pub fn ai_key(&self, provider: &str) -> Option<String> {
        self.get(AI, provider)
    }

    pub fn set_ai_key(&self, provider: &str, key: &str) -> KeyringResult<()> {
        self.set(AI, provider, key)
    }

    pub fn delete_ai_key(&self, provider: &str) -> KeyringResult<()> {
        self.delete(AI, provider)
    }

    /// An integration's access token (PAT or OAuth); `None` when absent.
    pub fn token(&self, provider: &str) -> Option<String> {
        self.get(INTEGRATION, provider)
    }

    pub fn set_token(&self, provider: &str, token: &str) -> KeyringResult<()> {
        self.set(INTEGRATION, provider, token)
    }

    pub fn delete_token(&self, provider: &str) -> KeyringResult<()> {
        self.delete(INTEGRATION, provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Credential Manager calls from parallel test threads race (a read
    /// right after a write can miss — observed under full-workspace
    /// load); serialize every test that touches the store.
    static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn vault() -> Vault {
        Vault::new(DEFAULT_PROFILE)
    }

    /// Entry names are a contract with existing installations.
    #[test]
    fn entry_names() {
        assert_eq!(vault().name("int", "github"), "int:github");
        assert_eq!(Vault::new("work").name("int", "github"), "work/int:github");
    }

    #[test]
    fn profiles_do_not_see_each_other() {
        let _store = STORE_LOCK.lock().unwrap();
        let provider = format!("test-profile-{}", std::process::id());
        let work = Vault::new("test-work");
        if work.set_token(&provider, "work-token").is_err() {
            eprintln!("skipping: no usable credential store");
            return;
        }
        assert_eq!(vault().token(&provider), None);
        assert_eq!(work.token(&provider).as_deref(), Some("work-token"));
        work.delete_token(&provider).unwrap();
        assert_eq!(work.token(&provider), None);
    }

    /// Unique service per test run so parallel tests never collide, and
    /// entries are cleaned up explicitly (the OS store outlives tests).
    fn test_kind(tag: &str) -> String {
        format!("test-{tag}-{}", std::process::id())
    }

    #[test]
    fn set_get_delete_roundtrip() {
        let _store = STORE_LOCK.lock().unwrap();
        let kind = test_kind("rt");
        let target = "https://example.invalid/repo";
        // Best-effort: skip when no credential store is available.
        if vault().set(&kind, target, "s3cret").is_err() {
            eprintln!("skipping: no usable credential store");
            return;
        }
        assert_eq!(vault().get(&kind, target).as_deref(), Some("s3cret"));
        // Replace.
        vault().set(&kind, target, "new").unwrap();
        assert_eq!(vault().get(&kind, target).as_deref(), Some("new"));
        // Delete.
        vault().delete(&kind, target).unwrap();
        assert_eq!(vault().get(&kind, target), None);
    }

    #[test]
    fn missing_entry_is_none() {
        let _store = STORE_LOCK.lock().unwrap();
        let kind = test_kind("miss");
        assert_eq!(vault().get(&kind, "https://nowhere.invalid"), None);
    }

    #[test]
    fn kinds_do_not_collide() {
        let _store = STORE_LOCK.lock().unwrap();
        // Same target under different kinds is different credentials.
        // (Real kind codes on purpose — the target is run-unique instead.)
        let target = format!("https://shared-{}.invalid", std::process::id());
        if vault().set("u", &target, "alice").is_err() {
            return; // no store; nothing to clean up anyway
        }
        if vault().set("pw", &target, "wonderland").is_err() {
            let _ = vault().delete("u", &target);
            return;
        }
        assert_eq!(vault().get("u", &target).as_deref(), Some("alice"));
        assert_eq!(vault().get("pw", &target).as_deref(), Some("wonderland"));
        let _ = vault().delete("u", &target);
        let _ = vault().delete("pw", &target);
    }

    #[test]
    fn integration_tokens_roundtrip_and_namespace() {
        let _store = STORE_LOCK.lock().unwrap();
        // Run-unique provider id so parallel runs never collide.
        let provider = format!("test-int-{}", std::process::id());
        if vault().set_token(&provider, "ghp_test").is_err() {
            eprintln!("skipping: no usable credential store");
            return;
        }
        assert_eq!(vault().token(&provider).as_deref(), Some("ghp_test"));
        // The `int:` namespace can't collide with `ai:`/askpass kinds.
        assert_eq!(vault().ai_key(&provider), None);
        assert_eq!(vault().get("u", &provider), None);
        vault().delete_token(&provider).unwrap();
        assert_eq!(vault().token(&provider), None);
    }

    #[test]
    fn ai_keys_roundtrip_and_namespace() {
        let _store = STORE_LOCK.lock().unwrap();
        // Run-unique provider name so parallel runs never collide.
        let name = format!("test-ai-{}", std::process::id());
        if vault().set_ai_key(&name, "sk-test").is_err() {
            eprintln!("skipping: no usable credential store");
            return;
        }
        assert_eq!(vault().ai_key(&name).as_deref(), Some("sk-test"));
        // Askpass kinds with the same target are a different credential —
        // the `ai:` namespace can't collide with `u:`/`pw:`/`p:` entries.
        assert_eq!(vault().get("u", &name), None);
        assert_eq!(vault().get("pw", &name), None);
        vault().delete_ai_key(&name).unwrap();
        assert_eq!(vault().ai_key(&name), None);
    }
}
