//! What GitGud says, in the language of the user.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Global, SharedString};
use gud_app::account::{
    AI_NAME_TAKEN, AI_SHARED_KEY, KEY_FOR_OTHER_SERVER, NEW_COMMITS, OTHER_ACCOUNT, OTHER_CONFLICT,
    OTHER_PROFILE, OTHER_SERVER, UNKNOWN_COMMITS,
};
use gud_app::ADDRESS_WITH_LOGIN;
use gud_i18n::{resolve_locale, Texts};

struct Current(&'static str, Arc<Texts>);

impl Global for Current {}

/// `saved` is the language from the settings, if one is.
pub fn init(saved: Option<&str>, cx: &mut App) {
    let locale = resolve_locale(saved, &system_language());
    cx.set_global(Current(locale, Arc::new(Texts::new(locale))));
}

/// The language they are in, such as `pt-PT`.
pub fn locale(cx: &App) -> &'static str {
    cx.global::<Current>().0
}

/// For texts with something put in, and for times.
pub fn texts(cx: &App) -> Arc<Texts> {
    cx.global::<Current>().1.clone()
}

/// `cx.t("common.cancel")`. The key stands there as a whole: a test of the
/// language files looks for it.
pub trait Translate {
    fn t(&self, key: &'static str) -> SharedString;
}

impl Translate for App {
    fn t(&self, key: &'static str) -> SharedString {
        self.global::<Current>().1.get(key).to_owned().into()
    }
}

/// An error of the core for the user: in words of their language when the core
/// did nothing, for a reason they can do something about.
pub fn error_text(error: &str, cx: &App) -> SharedString {
    match error {
        OTHER_PROFILE => cx.t("toasts.otherProfile"),
        OTHER_ACCOUNT => cx.t("toasts.otherAccount"),
        NEW_COMMITS => cx.t("toasts.newCommits"),
        UNKNOWN_COMMITS => cx.t("toasts.unknownCommits"),
        OTHER_CONFLICT => cx.t("toasts.otherConflict"),
        OTHER_SERVER => cx.t("toasts.otherServer"),
        KEY_FOR_OTHER_SERVER => cx.t("settings.aiForm.keyOtherServer"),
        AI_NAME_TAKEN => cx.t("settings.aiForm.nameCase"),
        AI_SHARED_KEY => cx.t("settings.aiForm.sharedKey"),
        ADDRESS_WITH_LOGIN => cx.t("toasts.addressWithLogin"),
        _ => error.to_owned().into(),
    }
}

/// A text of what stays while the language changes, such as the name of a field.
/// It is looked up whenever it is drawn.
#[derive(Clone)]
pub struct Words(Rc<dyn Fn(&App) -> SharedString>);

/// `words(|cx| cx.t("common.cancel"))`. Any other text is one as it is.
pub fn words(text: impl Fn(&App) -> SharedString + 'static) -> Words {
    Words(Rc::new(text))
}

impl Words {
    pub fn get(&self, cx: &App) -> SharedString {
        (self.0)(cx)
    }
}

impl From<SharedString> for Words {
    fn from(text: SharedString) -> Self {
        words(move |_| text.clone())
    }
}

impl From<String> for Words {
    fn from(text: String) -> Self {
        SharedString::from(text).into()
    }
}

impl From<&'static str> for Words {
    fn from(text: &'static str) -> Self {
        SharedString::from(text).into()
    }
}

/// The language Windows itself is in, such as `pt-PT`. That is what the web
/// page is told too.
fn system_language() -> String {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    let (mut count, mut names) = (0, [0u16; 512]);
    let mut length = names.len() as u32;
    // SAFETY: the length is that of the buffer, and the rest are plain numbers.
    let found = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut length)
    };
    if found == 0 {
        return String::new();
    }
    // Names with a zero after each; the first is the one that counts.
    let name = names.split(|unit| *unit == 0).next().unwrap_or_default();
    String::from_utf16_lossy(name)
}
