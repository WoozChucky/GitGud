//! What `app.ts` decides about updates.

use gud_ui_core::updates::*;
use gud_ui_core::{t, Label};
use serde_json::json;

const HOUR: i64 = 60 * 60_000;

#[test]
fn it_looks_every_four_hours_and_sooner_after_a_look_without_an_answer() {
    let mut looks = Looks::default();
    let start = 1_000 * HOUR;
    assert!(looks.is_time(start) && looks.is_time(start + TICK));
    looks.answered(start);
    assert!(!looks.is_time(start) && !looks.is_time(start + 4 * HOUR - 1));
    assert!(looks.is_time(start + 4 * HOUR));
    assert!(looks.is_time(start - HOUR), "the clock was set back");
}

#[test]
fn a_version_is_told_once() {
    let save = tell_once("0.2.0", |_| None).unwrap();
    assert_eq!((save.key.as_str(), &save.value), ("gg.update.told", &json!("0.2.0")));
    let saved = |key: &str| (key == save.key).then(|| save.value.clone());
    assert!(tell_once("0.2.0", saved).is_none());
    assert!(tell_once("0.2.1", saved).is_some());
}

#[test]
fn the_download_goes_to_a_hundred_percent() {
    let of = |received| percent(received, Some(60));
    assert_eq!([of(0), of(30), of(59), of(60), of(90)], [Some(0), Some(50), Some(98), Some(100), Some(100)]);
    assert_eq!([percent(30, None), percent(0, Some(0))], [None, None]);
    assert_eq!(percent(u64::MAX, Some(1)), Some(100));
}

#[test]
fn a_refusal_is_told_in_the_language_of_the_user() {
    let texts = gud_i18n::Texts::new("en");
    assert_eq!(refusal("busy: git"), busy());
    assert_eq!(refusal("busy: sign-in"), Refusal::Later(t("toasts.updateSignIn")));
    assert_eq!(refusal("busy: request"), Refusal::Later(t("toasts.updateRequest")));
    for (error, text) in [
        ("update: unreachable: 503: busy", "The update server could not be reached: 503: busy"),
        ("update: stalled", "The download was given up, because nothing arrived any more."),
        ("update: upToDate", "GitGud is up to date already."),
        ("update: tomorrow", "update: tomorrow"),
        ("something else: here", "something else: here"),
    ] {
        let Refusal::Failed(label) = refusal(error) else { panic!("{error}") };
        assert_eq!(label.text(&texts), text);
    }
}

/// The core has a test of its own that these are all it can say.
#[test]
fn every_reason_has_a_text() {
    let page: serde_json::Value =
        serde_json::from_str(include_str!("../../../../app/ui/i18n/en.json")).unwrap();
    let texts = gud_i18n::Texts::new("en");
    for (name, text) in page["updateError"].as_object().unwrap() {
        let Refusal::Failed(label) = refusal(&format!("update: {name}: why")) else { panic!("{name}") };
        assert!(!matches!(label, Label::Plain(_)), "{name}");
        assert_eq!(label.text(&texts), text.as_str().unwrap().replace("{reason}", "why"));
    }
}
