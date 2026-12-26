//! Faults on purpose, for `tools/test-switch.ps1`: what cannot be had otherwise
//! on a computer on which everything works.

/// Whether the program is to fail here. `GITGUD_NATIVE_FAIL` names the place;
/// programs that are shipped do not look at it.
pub fn at(place: &str) -> bool {
    cfg!(debug_assertions) && std::env::var("GITGUD_NATIVE_FAIL").is_ok_and(|fault| fault == place)
}

#[allow(clippy::panic)] // that is what it is for
pub(crate) fn panics() -> ! {
    panic!("on purpose")
}
