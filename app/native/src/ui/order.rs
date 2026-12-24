//! The order of names in lists.

use std::ptr::{null, null_mut, NonNull};

use windows_sys::Win32::Globalization::{ucol_close, ucol_getSortKey, ucol_open, UCollator};

/// Names as people sort them in the user's language: small and capital letters
/// together, letters with accents beside those without, and signs first.
///
/// This is `localeCompare` of the web interface. Both take the order from ICU,
/// which is part of Windows; Windows' older functions put signs elsewhere.
pub struct Order(Option<NonNull<UCollator>>);

impl Default for Order {
    fn default() -> Self {
        Self::of(null())
    }
}

impl Order {
    /// `language` is a text that ends with a zero, or null for the user's.
    fn of(language: *const u8) -> Self {
        let mut status = 0;
        // SAFETY: both pointers are valid during the call.
        let collator = unsafe { ucol_open(language, &mut status) };
        Self(NonNull::new(collator))
    }

    /// The names stand in the order of the bytes of their keys.
    pub fn key(&self, name: &str) -> Vec<u8> {
        self.icu_key(name).unwrap_or_else(|| name.to_lowercase().into_bytes())
    }

    fn icu_key(&self, name: &str) -> Option<Vec<u8>> {
        let collator = self.0?.as_ptr();
        let wide: Vec<u16> = name.encode_utf16().collect();
        let length = i32::try_from(wide.len()).ok()?;
        let mut key = vec![0; wide.len() * 2 + 16]; // enough for nearly all
        loop {
            // SAFETY: the collator is open, and both lengths are those of the
            // buffers.
            let needed = unsafe {
                let room = i32::try_from(key.len()).ok()?;
                ucol_getSortKey(collator, wide.as_ptr(), length, key.as_mut_ptr(), room)
            };
            let needed = usize::try_from(needed).ok().filter(|needed| *needed > 0)?;
            let fits = needed <= key.len();
            key.resize(needed, 0);
            if fits {
                return Some(key);
            }
        }
    }
}

impl Drop for Order {
    fn drop(&mut self) {
        // SAFETY: it was opened by `of` and nobody else has it. Null does
        // nothing.
        unsafe { ucol_close(self.0.map_or(null_mut(), NonNull::as_ptr)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(language: &std::ffi::CStr, names: &[&'static str]) -> Vec<&'static str> {
        let order = Order::of(language.as_ptr().cast());
        assert!(order.0.is_some(), "Windows has no ICU");
        let mut names = names.to_vec();
        names.sort();
        names.sort_by_cached_key(|name| order.key(name));
        names
    }

    /// Made by `localeCompare(…, 'en')` of ICU 78, which Node and Chromium have.
    const WEB: [&str; 47] = [
        " a",
        "_layout.tsx",
        "-a",
        ".gitignore",
        "(group)",
        "[id].tsx",
        "@types",
        "$file",
        "acao.md",
        "ação.md",
        "acção.md",
        "äpfel",
        "apple",
        "e",
        "éa",
        "eb",
        "file's",
        "file’s",
        "foo bar.rs",
        "foo_bar.rs",
        "foo-bar.rs",
        "foo,a.rs",
        "foo.rs",
        "Foo.rs",
        "foo(1).rs",
        "foo[1].rs",
        "foo{a}.rs",
        "foo@2.rs",
        "foo#a.rs",
        "foo+a.rs",
        "foo~",
        "foo$a.rs",
        "foo10.rs",
        "foo2.rs",
        "main_window.rs",
        "main-window.rs",
        "main.rs",
        "nu",
        "ñu",
        "nz",
        "readme",
        "README",
        "ss",
        "ß",
        "zebra",
        "Zoo",
        "Ω",
    ];

    #[test]
    fn names_are_in_the_order_of_the_web_interface() {
        let mut mixed = WEB;
        mixed.reverse();
        assert_eq!(sorted(c"en", &mixed), WEB);
        assert_eq!(sorted(c"pt_PT", &mixed), WEB);
    }

    #[test]
    fn each_language_has_its_own_letters() {
        assert_eq!(sorted(c"es", &["ñu", "nz", "nu"]), ["nu", "nz", "ñu"]);
        assert_eq!(sorted(c"en", &["ñu", "nz", "nu"]), ["nu", "ñu", "nz"]);
    }

    #[test]
    fn a_long_name_has_a_whole_key() {
        let order = Order::default();
        let long = "日本ñ—".repeat(5000);
        assert!(order.key(&format!("{long}a")) < order.key(&format!("{long}b")));
        assert_eq!(order.key("same"), order.key("same"));
        assert!(order.key("") < order.key("a"));
    }

    #[test]
    fn without_icu_names_are_still_in_order() {
        let order = Order(None);
        assert!(order.key("Apple") < order.key("banana"));
    }
}
