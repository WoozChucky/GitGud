//! Addresses of servers as people type them.

use reqwest::Url;

/// Such an address would show a password wherever it is shown. The interfaces
/// have words of their own for it.
pub const ADDRESS_WITH_LOGIN: &str =
    "nothing was saved: this address has a login in it (what stands before the @)";

/// Whether there is a name or a password in an address.
pub fn has_login(address: &str) -> bool {
    match Url::parse(address.trim()) {
        Ok(url) => !url.username().is_empty() || url.password().is_some(),
        // Whoever reads it later may be less strict.
        Err(_) => address.split(['/', '\\', '?', '#']).nth(2).is_some_and(|host| host.contains('@')),
    }
}

/// Whether two addresses are at the same server: scheme, host and port. A secret
/// made for one may go to the other.
pub fn is_same_server(one: &str, other: &str) -> bool {
    match (Url::parse(one.trim()), Url::parse(other.trim())) {
        (Ok(one), Ok(other)) => one.origin() == other.origin(),
        _ => one == other,
    }
}

/// Whether two addresses are one and the same, however they are written.
pub fn is_same_address(one: &str, other: &str) -> bool {
    let rest = |address: &str| {
        let url = Url::parse(address.trim()).ok()?;
        Some((url.path().trim_end_matches('/').to_string(), url.query().map(String::from)))
    };
    is_same_server(one, other) && rest(one) == rest(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_in_an_address_is_found() {
        for address in [
            "https://me:secret@git.example.org/",
            "https://secret@git.example.org",
            " http://:secret@git.example.org:8080/x ",
            "https://me:secret@git.example.org:port/",
            "https:/\\me@git.example.org",
        ] {
            assert!(has_login(address), "{address}");
        }
        for address in
            ["https://git.example.org/@me/x", "https://git.example.org/?a=b@c", "", "me@example.org"]
        {
            assert!(!has_login(address), "{address}");
        }
    }

    #[test]
    fn the_same_address_can_be_written_in_many_ways() {
        let address = "https://git.example.org/git";
        for same in [
            "https://git.example.org/git/",
            "HTTPS://GIT.example.org:443/git//",
            " https://git.example.org/git",
        ] {
            assert!(is_same_address(address, same), "{same}");
        }
        for path in
            ["https://git.example.org", "https://git.example.org/Git", "https://git.example.org/git?a=b"]
        {
            assert!(!is_same_address(address, path) && is_same_server(address, path), "{path}");
        }
        for server in
            ["http://git.example.org/git", "https://git.example.org:444/git", "https://example.org/git"]
        {
            assert!(!is_same_address(address, server) && !is_same_server(address, server), "{server}");
        }
        assert!(is_same_address("none", "none") && !is_same_address("none", "other"));
    }
}
