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
//!
//! Windows does not tell `Work` from `work` in the name of an entry, so names
//! that differ in nothing else share one secret ([`is_same_name`]).
//!
//! A GitGud with a config folder of its own (`GUD_CONFIG_DIR`) has entries of
//! its own too: `test-<start of the folder's SHA-256>/` comes before the rest
//! of the name. Trying something out never changes a saved login.

use keyring::v1::{Entry, Result as KeyringResult};
use sha2::{Digest, Sha256};

use crate::profiles::DEFAULT_PROFILE;
use crate::Settings;

/// Service name visible in the OS credential store (Credential Manager
/// "Generic Credential" entries).
pub const SERVICE: &str = "GitGud";

/// Integrations that store a token, by provider id.
pub const PROVIDERS: [&str; 7] =
    ["github", "gitlab", "bitbucket", "azure-devops", "codeberg", "jira", "trello"];

/// Kinds outside the askpass wire codes (`u`/`pw`/`p`): API keys of AI
/// providers (target = provider name) and integration tokens (target =
/// provider id). Neither ever touches a settings file.
pub(crate) const AI: &str = "ai";
pub(crate) const INTEGRATION: &str = "int";

/// Whether two names may lead to the same entry. Yes for a few that Windows does
/// tell apart, such as `ß` and `ẞ`, which nobody should rely on.
pub fn is_same_name(one: &str, other: &str) -> bool {
    let plain = |name: &str| name.to_uppercase().to_lowercase();
    plain(one) == plain(other)
}

/// The secrets, once they are kept in memory. As in Windows, names are compared
/// without their case, and a secret has at most 2560 bytes.
#[cfg(feature = "memory-credentials")]
mod memory {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

    use keyring::v1::{Error, Result};

    #[derive(Default)]
    pub struct Entries {
        secrets: HashMap<String, String>,
        /// Profiles whose secrets cannot be changed.
        pub stuck: HashSet<String>,
    }

    pub static ENTRIES: OnceLock<Mutex<Entries>> = OnceLock::new();

    pub fn entries() -> Option<MutexGuard<'static, Entries>> {
        // For a program that a test starts, which cannot call `use_memory`.
        if std::env::var_os("GUD_TEST_SECRETS").is_some() {
            super::use_memory();
        }
        Some(ENTRIES.get()?.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Windows compares capital letters, one by one, and `ı` is no `I`.
    pub fn plain(name: &str) -> String {
        let capital = |char: char| {
            let mut capitals = char.to_uppercase();
            let only = capitals.next().filter(|_| capitals.next().is_none());
            only.filter(|capital| capital.is_ascii() == char.is_ascii()).unwrap_or(char)
        };
        name.chars().map(capital).collect()
    }

    impl Entries {
        fn check(&self, profile: &str) -> Result<()> {
            match self.stuck.contains(profile) {
                true => Err(Error::NoStorageAccess("a test wants it so".into())),
                false => Ok(()),
            }
        }

        pub fn get(&self, name: &str) -> Result<String> {
            self.secrets.get(&plain(name)).cloned().ok_or(Error::NoEntry)
        }

        pub fn set(&mut self, profile: &str, name: &str, secret: &str) -> Result<()> {
            self.check(profile)?;
            if secret.encode_utf16().count() * 2 > 2560 {
                return Err(Error::TooLong("password encoded as UTF-16".into(), 2560));
            }
            self.secrets.insert(plain(name), secret.to_string());
            Ok(())
        }

        pub fn delete(&mut self, profile: &str, name: &str) -> Result<()> {
            self.check(profile)?;
            self.secrets.remove(&plain(name)).map(drop).ok_or(Error::NoEntry)
        }
    }
}

/// Keeps all secrets of this process in memory from now on, so that nothing
/// is read from or written to Windows. For tests; call it before anything else.
#[cfg(feature = "memory-credentials")]
pub fn use_memory() {
    memory::ENTRIES.get_or_init(Default::default);
}

/// Nothing can store or delete a secret of this profile, until `stuck` is false.
/// For tests, after `use_memory`.
#[cfg(feature = "memory-credentials")]
pub fn set_stuck(profile: &str, stuck: bool) {
    if let Some(mut entries) = memory::entries() {
        if stuck {
            entries.stuck.insert(profile.to_string());
        } else {
            entries.stuck.remove(profile);
        }
    }
}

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

    pub(crate) fn name(&self, kind: &str, target: &str) -> String {
        self.name_in(Settings::own_dir().as_deref(), kind, target)
    }

    /// `own_dir` is the folder in `GUD_CONFIG_DIR`, if one is set.
    fn name_in(&self, own_dir: Option<&str>, kind: &str, target: &str) -> String {
        let copy = own_dir.map_or(String::new(), |dir| {
            let digest = Sha256::digest(dir.as_bytes());
            let start: String = digest.iter().take(4).map(|byte| format!("{byte:02x}")).collect();
            format!("test-{start}/")
        });
        if self.profile == DEFAULT_PROFILE {
            format!("{copy}{kind}:{target}")
        } else {
            format!("{copy}{}/{kind}:{target}", self.profile)
        }
    }

    fn entry(&self, kind: &str, target: &str) -> KeyringResult<Entry> {
        Entry::new(SERVICE, &self.name(kind, target))
    }

    /// Look up a stored credential. `None` when absent (the caller should
    /// prompt); store errors also yield `None` so a broken keyring degrades
    /// to "ask the user" instead of failing the git operation.
    pub fn get(&self, kind: &str, target: &str) -> Option<String> {
        self.read(kind, target).ok().flatten()
    }

    /// The same for whoever has to know that there is none.
    pub fn read(&self, kind: &str, target: &str) -> KeyringResult<Option<String>> {
        match self.lookup(kind, target) {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::v1::Error::NoEntry) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn lookup(&self, kind: &str, target: &str) -> KeyringResult<String> {
        #[cfg(feature = "memory-credentials")]
        if let Some(entries) = memory::entries() {
            return entries.get(&self.name(kind, target));
        }
        self.entry(kind, target)?.get_password()
    }

    /// Store (or replace) a credential.
    pub fn set(&self, kind: &str, target: &str, secret: &str) -> KeyringResult<()> {
        #[cfg(feature = "memory-credentials")]
        if let Some(mut entries) = memory::entries() {
            return entries.set(&self.profile, &self.name(kind, target), secret);
        }
        self.entry(kind, target)?.set_password(secret)
    }

    /// Remove a stored credential (escape hatch for wrong/stale secrets).
    pub fn delete(&self, kind: &str, target: &str) -> KeyringResult<()> {
        #[cfg(feature = "memory-credentials")]
        if let Some(mut entries) = memory::entries() {
            return entries.delete(&self.profile, &self.name(kind, target));
        }
        self.entry(kind, target)?.delete_credential()
    }

    /// The same, but one that is gone already is no error.
    pub fn forget(&self, kind: &str, target: &str) -> KeyringResult<()> {
        match self.delete(kind, target) {
            Err(keyring::v1::Error::NoEntry) => Ok(()),
            result => result,
        }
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

    pub fn forget_token(&self, provider: &str) -> KeyringResult<()> {
        self.forget(INTEGRATION, provider)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Credential Manager calls from parallel test threads race (a read
    /// right after a write can miss — observed under full-workspace
    /// load); serialize every test that touches the store, or the variable
    /// its names depend on.
    pub(crate) static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn vault() -> Vault {
        Vault::new(DEFAULT_PROFILE)
    }

    /// Entry names are a contract with existing installations.
    #[test]
    fn entry_names() {
        assert_eq!(vault().name_in(None, "int", "github"), "int:github");
        assert_eq!(Vault::new("work").name_in(None, "int", "github"), "work/int:github");
    }

    /// `printf 'C:\\GitGud test' | sha256sum` starts with e896e873.
    #[test]
    fn a_config_folder_of_its_own_has_entries_of_its_own() {
        let name = |vault: Vault| vault.name_in(Some(r"C:\GitGud test"), "int", "github");
        assert_eq!(name(vault()), "test-e896e873/int:github");
        assert_eq!(name(Vault::new("work")), "test-e896e873/work/int:github");
        assert_ne!(vault().name_in(Some(r"C:\other"), "int", "github"), name(vault()));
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

    /// What `is_same_name` refuses and what the memory of the tests does has to
    /// be what Windows does.
    #[cfg(windows)]
    #[test]
    fn names_are_the_same_as_in_windows() {
        let _store = STORE_LOCK.lock().unwrap();
        let start = format!("test-names-{}-", std::process::id());
        for (one, other) in [
            ("OpenAI", "openai"),
            ("ÁÇÃO ñ", "áção Ñ"),
            ("Привет", "пРИВЕТ"),
            ("straße", "STRASSE"),
            ("straße", "straẞe"),
            ("ı", "I"),
            ("ſ", "s"),
            ("one", "One "),
            ("one", "two"),
        ] {
            let (one, other) = (format!("{start}{one}"), format!("{start}{other}"));
            if vault().set_ai_key(&one, "secret").is_err() {
                eprintln!("skipping: no usable credential store");
                return;
            }
            let shares = vault().ai_key(&other).is_some();
            vault().delete_ai_key(&one).unwrap();
            assert!(!shares || is_same_name(&one, &other), "{one} and {other} have one secret");
            #[cfg(feature = "memory-credentials")]
            assert_eq!(shares, memory::plain(&one) == memory::plain(&other), "{one}, {other}");
            if one.ends_with("OpenAI") {
                assert!(shares, "Windows tells them apart by now");
            }
        }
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
