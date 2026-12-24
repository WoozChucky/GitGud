use std::fmt;

/// An address that starts with `http://` or `https://`. There is no other way
/// to make one, so nothing else can end up behind a link.
///
/// What follows the scheme is as the author wrote it. Whoever opens it still
/// goes through `gud_terminal::open_url`, which refuses blanks, control
/// characters and quotes.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WebUrl(String);

impl WebUrl {
    pub fn new(url: &str) -> Option<WebUrl> {
        is_web(url).then(|| WebUrl(url.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WebUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for WebUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

pub(crate) fn is_web(url: &str) -> bool {
    ["https://", "http://"]
        .iter()
        .any(|scheme| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_can_be_made() {
        for web in ["https://x.test", "http://x.test/a?b#c", "HTTPS://X.test", "hTTp://1.2.3.4:5/"] {
            assert_eq!(WebUrl::new(web).map(|url| url.to_string()).as_deref(), Some(web));
        }
        for other in [
            "",
            "javascript:alert(1)",
            "JavaScript://https://x.test",
            "data:text/html,x",
            "file:///c:/windows",
            "mailto:a@b.test",
            "ms-settings:",
            r"\\server\share",
            "//server/share",
            r"C:\Windows\System32\calc.exe",
            "https:x.test",
            "https:/x.test",
            r"https:\\x.test",
            " https://x.test",
            "\u{1}https://x.test",
            "ht\ttps://x.test",
            "ht\ntps://x.test",
            "http\u{0}://x.test",
            "http\u{17f}://x.test",
            "\u{feff}https://x.test",
            "h\u{e9}",
            "\u{1f600}\u{1f600}",
        ] {
            assert_eq!(WebUrl::new(other), None, "{other:?}");
        }
    }
}
