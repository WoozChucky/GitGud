use gud_i18n::Texts;
use gud_ui_core::{since, t, Label};

#[test]
fn a_label_is_told_in_any_language() {
    let label = t("menu.mergeIntoX").with("source", "{target}").with("target", "main");
    assert_eq!(label.text(&Texts::new("en")), "Merge {target} into main");
    assert_ne!(label.text(&Texts::new("es")), label.text(&Texts::new("en")));
    assert_eq!(t("common.save").text(&Texts::new("pt-PT")), "Guardar");
    assert_eq!(Label::Plain("menu.push".into()).text(&Texts::new("en")), "menu.push");
}

#[test]
fn a_clock_that_was_set_back_makes_nobody_wait() {
    assert_eq!(since(10, 25), 15);
    assert!(since(i64::MIN, i64::MAX) > 0);
    assert_eq!(since(1_000_000, 10), i64::MAX);
}
