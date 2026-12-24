//! Alone in its program, because it changes the environment.

use std::ffi::OsString;

use gud_app::lifecycle::interface::{take_forced, Interface};

#[test]
fn the_argument_goes_before_the_variable_and_neither_is_passed_on() {
    let forced = |variable: Option<&str>, args: &[&str]| {
        match variable {
            Some(value) => std::env::set_var("GUD_INTERFACE", value),
            None => std::env::remove_var("GUD_INTERFACE"),
        }
        let mut args = args.iter().map(OsString::from).collect();
        let forced = take_forced(&mut args);
        assert_eq!(std::env::var_os("GUD_INTERFACE"), None);
        assert_eq!(args, ["gitgud.exe", "C:\\x"]);
        forced
    };
    let plain = ["gitgud.exe", "C:\\x"];
    assert_eq!(forced(None, &plain), None);
    assert_eq!(forced(Some("native"), &plain), Some(Interface::Native));
    assert_eq!(forced(Some(" Web "), &plain), Some(Interface::Web));
    assert_eq!(forced(Some("hologram"), &plain), None);
    assert_eq!(forced(Some("native"), &["gitgud.exe", "--interface", "web", "C:\\x"]), Some(Interface::Web));
}
