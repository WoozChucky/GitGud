//! The state all commands share: settings per profile, and turns at a
//! repository's remotes.
#![allow(clippy::disallowed_methods)] // looks into the vault of each profile

mod common;

use std::path::PathBuf;
use std::time::Duration;

use gud_store::{ProfileDraft, Profiles, Settings, Vault};

/// The only test here that needs settings: all in this file share them.
#[tokio::test]
async fn settings_and_tokens_go_to_the_profile_they_are_for() {
    let folder = common::config();
    let mut profiles = Profiles::load().unwrap();
    let draft =
        ProfileDraft { name: "Work".into(), color: "blue".into(), git_name: "".into(), git_email: "".into() };
    let work = profiles.create(&folder, draft).unwrap();
    profiles.save().unwrap();
    let home = profiles.active.clone();
    let (core, _) = common::core();
    let clone_dir = |profile: &str| Settings::load_profile(profile).unwrap().clone_dir;

    core.update_settings(&work, |s| s.clone_dir = Some("C:/work".into())).unwrap();
    assert_eq!((clone_dir(&home), clone_dir(&work)), (None, Some(PathBuf::from("C:/work"))));
    core.update_settings(&home, |s| s.clone_dir = Some("C:/home".into())).unwrap();
    assert_eq!(clone_dir(&home), Some(PathBuf::from("C:/home")));
    assert_eq!(clone_dir(&work), Some(PathBuf::from("C:/work")));

    // The `gud` command, while GitGud is open.
    Settings::load_profile(&home).unwrap().change(|s| s.oauth.github_client_id = Some("id".into())).unwrap();
    core.add_favorite("C:/a".into()).unwrap();
    let saved = Settings::load_profile(&home).unwrap();
    assert_eq!((saved.oauth.github_client_id.as_deref(), saved.favorite_repos.len()), (Some("id"), 1));
    assert_eq!(core.oauth_client_ids(home.as_str().into()).unwrap().github.as_deref(), Some("id"));

    core.store_token(&Vault::new(&work), "github", "work-token").unwrap();
    assert_eq!(Vault::new(&home).token("github"), None);
    assert_eq!(Vault::new(&work).token("github").as_deref(), Some("work-token"));

    let gone = Err("this profile no longer exists".to_string());
    assert_eq!(core.update_settings("gone", |_| panic!("changed the settings of nobody")), gone);
    assert_eq!(core.store_token(&Vault::new("gone"), "github", "token"), gone);
    assert_eq!(Vault::new("gone").token("github"), None);
}

#[tokio::test]
async fn one_at_a_time_talks_to_a_repositorys_remotes() {
    let (core, _) = common::core();
    let turn = core.remote_turn("C:/a").await;
    assert!(core.remote_turns("C:/a").try_lock_owned().is_err(), "somebody has the turn");
    // A clone is the same GitGud.
    let next = tokio::spawn({
        let core = core.clone();
        async move { drop(core.remote_turn("C:/a").await) }
    });
    drop(core.remote_turn("C:/b").await); // another repository need not wait
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!next.is_finished());
    drop(turn);
    tokio::time::timeout(Duration::from_secs(5), next).await.expect("its turn never came").unwrap();
}
