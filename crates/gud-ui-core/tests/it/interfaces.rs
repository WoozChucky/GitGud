use gud_i18n::Texts;
use gud_ui_core::interfaces::*;
use gud_ui_core::updates::Refusal;

/// The core has a test of its own that these are all it can say.
#[test]
fn a_refusal_is_told_in_the_language_of_the_user() {
    let texts = Texts::new("en");
    assert_eq!(refusal("busy: git"), busy());
    for (error, later, text) in [
        ("busy: git", true, "Git is still working"),
        ("busy: sign-in", true, "sign-in in the browser"),
        ("busy: request", true, "being sent"),
        ("interface: unsavedText", false, "cannot be saved"),
        ("interface: failed: no file: x", false, "did not start on this PC: no file: x"),
        ("there is no window yet", false, "there is no window yet"),
    ] {
        let (is_later, label) = match refusal(error) {
            Refusal::Later(label) => (true, label),
            Refusal::Failed(label) => (false, label),
        };
        let said = label.text(&texts);
        assert!(is_later == later && said.contains(text), "{error}: {said}");
    }
}
