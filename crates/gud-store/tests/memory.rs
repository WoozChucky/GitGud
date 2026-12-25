//! Secrets kept in memory. A file of its own, because `use_memory` counts for
//! the whole process.

use gud_store::credentials::{set_stuck, use_memory, Vault, SERVICE};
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

    set_stuck("default", true);
    home.set_ai_key("OpenAI", "new").unwrap_err();
    home.delete_ai_key("OpenAI").unwrap_err();
    work.set_ai_key("OpenAI", "of work").unwrap();
    assert_eq!(home.ai_key("OpenAI").as_deref(), Some("key"));
    set_stuck("default", false);
    home.delete_ai_key("openAI").unwrap();
    assert_eq!(home.ai_key("OpenAI"), None);
}
