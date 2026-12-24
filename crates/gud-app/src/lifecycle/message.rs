//! What GitGud has to say before there is an interface: in a message box of
//! Windows, with the texts of `app/ui/i18n`.

use serde_json::Value;

/// Each language as `app/ui/app/i18n.ts` names it. English is the first.
const LANGUAGES: [(&str, &str); 3] = [
    ("en", include_str!("../../../../app/ui/i18n/en.json")),
    ("es", include_str!("../../../../app/ui/i18n/es.json")),
    ("pt-PT", include_str!("../../../../app/ui/i18n/pt-PT.json")),
];

/// The language the user chose, else that of Windows if GitGud has it, else
/// English. The same rule as in `resolveLocale`.
fn language(saved: Option<&str>, system: &str) -> &'static str {
    let start = |code: &str| code.split('-').next().unwrap_or_default().to_lowercase();
    let chosen = LANGUAGES.iter().find(|(code, _)| Some(*code) == saved);
    let known = || LANGUAGES.iter().find(|(code, _)| start(code) == start(system));
    chosen.or_else(known).unwrap_or(&LANGUAGES[0]).1
}

fn text(language: &str, key: &str) -> String {
    let texts: Value = serde_json::from_str(language).unwrap_or_default();
    let text = key.split('.').try_fold(&texts, |found, part| found.get(part)).and_then(Value::as_str);
    text.unwrap_or(key).to_string()
}

fn t(key: &str) -> String {
    let saved = gud_store::Settings::load().ok().and_then(|settings| settings.ui.locale);
    text(language(saved.as_deref(), &system::language()), key)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    RunsAsAdministrator,
    DoesNotAnswer,
    /// It does not answer; a question whether to close it.
    MayBeClosed,
}

/// Waits until the user has read it. True for a question answered with yes.
pub fn show(message: Message) -> bool {
    let text = match message {
        Message::RunsAsAdministrator => t("start.elevated"),
        Message::DoesNotAnswer => t("start.silent"),
        Message::MayBeClosed => t("start.silentClose"),
    };
    system::show(&text, message == Message::MayBeClosed)
}

#[cfg(windows)]
mod system {
    use std::ptr::null_mut;

    use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_YESNO,
    };

    use crate::lifecycle::wide;

    /// The language Windows is shown in, such as `pt-PT`.
    pub fn language() -> String {
        let mut name = [0u16; 85];
        // SAFETY: `name` has room for as many characters as are announced.
        let length = unsafe {
            let language = u32::from(GetUserDefaultUILanguage());
            LCIDToLocaleName(language, name.as_mut_ptr(), name.len() as i32, 0)
        };
        // The zero at the end counts.
        String::from_utf16_lossy(&name[..(length.max(1) - 1) as usize])
    }

    /// Waits until the user has read it. A question is answered by true for
    /// yes; "no" is what happens by accident.
    pub fn show(text: &str, question: bool) -> bool {
        let (text, title) = (wide(text), wide("GitGud"));
        let buttons = if question { MB_YESNO | MB_DEFBUTTON2 } else { MB_OK };
        // SAFETY: both texts end with a zero and live as long as the call.
        unsafe {
            // No window has been made yet that would set this for the program;
            // without it the text is blurred on a scaled screen.
            let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let style = buttons | MB_ICONWARNING | MB_SETFOREGROUND;
            let answer = MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), style);
            SetThreadDpiAwarenessContext(before);
            answer == IDYES
        }
    }
}

#[cfg(not(windows))]
mod system {
    pub fn language() -> String {
        String::new()
    }

    pub fn show(text: &str, _: bool) -> bool {
        eprintln!("GitGud: {text}");
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_the_texts() {
        let mut seen = std::collections::HashSet::new();
        for (code, texts) in LANGUAGES {
            for key in ["start.elevated", "start.silent", "start.silentClose"] {
                let text = text(texts, key);
                assert!(text.contains("GitGud") && text != key, "{code} {key}: {text}");
                assert!(seen.insert(text), "{code} {key} is not translated");
            }
        }
    }

    #[test]
    fn the_language_follows_the_user_then_windows() {
        let code = |saved, system| {
            let texts = language(saved, system);
            LANGUAGES.iter().find(|(_, all)| *all == texts).unwrap().0
        };
        for (saved, system, wanted) in [
            (Some("es"), "pt-PT", "es"),
            (Some("xx"), "es-ES", "es"),
            (None, "pt-BR", "pt-PT"),
            (None, "en-GB", "en"),
            (None, "de-DE", "en"),
            (None, "", "en"),
        ] {
            assert_eq!(code(saved, system), wanted, "{saved:?} {system}");
        }
        assert!(!cfg!(windows) || system::language().contains('-'));
    }
}
