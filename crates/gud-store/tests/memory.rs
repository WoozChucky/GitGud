//! Secrets kept in memory. A file of its own, because `use_memory` counts for
//! the whole process.

use gud_store::credentials::{set_stuck, use_memory, Vault, SERVICE};
use gud_store::{Login, Settings, StoreError};
use keyring::v1::Entry;

#[test]
fn secrets_in_memory_never_reach_windows() {
    // So that the name below is the whole name.
    std::env::remove_var("GUD_CONFIG_DIR");
    let target = format!("https://memory-{}.invalid", std::process::id());
    use_memory();
    let (home, work) = (Vault::new("default"), Vault::new("work"));
    home.set("pw", &target, "s3cret").unwrap();
    let in_windows = Entry::new(SERVICE, &format!("pw:{target}")).and_then(|entry| {
        entry.get_password()?;
        entry.delete_credential()
    });
    assert!(in_windows.is_err(), "the secret was in the Credential Manager");

    assert_eq!(home.get("pw", &target).as_deref(), Some("s3cret"));
    assert_eq!(work.get("pw", &target), None);
    home.set("pw", &target, "new").unwrap();
    assert_eq!(home.get("pw", &target).as_deref(), Some("new"));
    home.delete("pw", &target).unwrap();
    assert_eq!(home.get("pw", &target), None);
    // As in Windows: there is nothing to delete, names have no case, and what
    // is too long is refused.
    assert!(home.delete("pw", &target).is_err());
    home.set_ai_key("OpenAI", "key").unwrap();
    assert_eq!(home.ai_key("openai").as_deref(), Some("key"));
    home.set_ai_key("OpenAI", &"k".repeat(1281)).unwrap_err();
    assert_eq!(home.ai_key("OpenAI").as_deref(), Some("key"));

    // Not even while the settings are being saved, which is when GitGud could
    // crash, is there a token beside a server it was not made for.
    let folder = tempfile::tempdir().unwrap();
    std::env::set_var("GUD_CONFIG_DIR", folder.path());
    let mut settings = Settings { profile: "work".into(), ..Settings::default() };
    settings.change(|s| s.hosting.github_base_url = Some("https://old.invalid".into())).unwrap();
    work.set_token("github", "of old").unwrap();
    let change = |settings: &mut Settings, token, crashes: bool| {
        let new = |url: &mut Option<String>| *url = Some("https://new.invalid".into());
        settings.change_login(
            Login::Integration("github"),
            token,
            |s| &mut s.hosting.github_base_url,
            new,
            |settings, change| {
                assert_eq!(work.token("github"), None, "before it is saved");
                settings.change(change).unwrap();
                assert_eq!(work.token("github"), None, "as soon as it is saved");
                assert!(!crashes, "a crash");
                Ok(())
            },
        )
    };
    let crash = std::panic::AssertUnwindSafe(|| change(&mut settings.clone(), Some("of new"), true));
    assert!(std::panic::catch_unwind(crash).is_err());
    let mut saved = Settings::load_profile("work").unwrap();
    let url = saved.hosting.github_base_url.clone();
    assert_eq!((url.as_deref(), work.token("github")), (Some("https://new.invalid"), None));
    // Whoever has not read them again knows another server.
    assert!(matches!(change(&mut settings, Some("of old"), false), Err(StoreError::Moved)));
    change(&mut saved, Some("of new"), false).unwrap();
    assert_eq!(work.token("github").as_deref(), Some("of new"));
    work.delete_token("github").unwrap();
    std::env::remove_var("GUD_CONFIG_DIR");

    set_stuck("default", true);
    home.set_ai_key("OpenAI", "new").unwrap_err();
    home.delete_ai_key("OpenAI").unwrap_err();
    work.set_ai_key("OpenAI", "of work").unwrap();
    assert_eq!(home.ai_key("OpenAI").as_deref(), Some("key"));
    set_stuck("default", false);
    home.delete_ai_key("openAI").unwrap();
    assert_eq!(home.ai_key("OpenAI"), None);
}
