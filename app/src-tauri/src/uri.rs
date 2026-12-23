//! `gitgud://` URI parsing. Pure module — no Tauri deps, fully
//! unit-testable. Splits a URI into `{cmd, path}`; for the `repo` command on
//! Windows the leading `/` is stripped and the path safely decoded.
//! Hand-rolled to keep the dependency graph lean.

/// A parsed `gitgud:` URI. `cmd` is the host segment (lowercased, matching
/// WHATWG URL host semantics); `path` is everything after it, query/fragment
/// stripped (v1 commands take no params).
pub struct UriRequest {
    pub cmd: String,
    pub path: String,
}

const SCHEME: &str = "gitgud";

/// Parse a `gitgud://…` or `gitgud:…` URI (scheme case-insensitive).
/// Returns `None` when the scheme isn't ours — the caller decides whether
/// the input is something else entirely (e.g. a plain path).
pub fn parse_uri(input: &str) -> Option<UriRequest> {
    let (scheme, rest) = input.split_once(':')?;
    if !scheme.eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let (cmd, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // v1 commands take no query params; strip `?query` and `#fragment`.
    let path = path.split(['?', '#']).next().unwrap_or(path);
    Some(UriRequest { cmd: cmd.to_ascii_lowercase(), path: path.to_string() })
}

/// Percent-decode as UTF-8;
/// on any invalid escape or invalid UTF-8, return the input unchanged.
pub fn safe_decode(input: &str) -> String {
    decode_percent(input).unwrap_or_else(|| input.to_string())
}

fn decode_percent(input: &str) -> Option<String> {
    if !input.contains('%') {
        return Some(input.to_string());
    }
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 3 <= bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Resolve one argv element to an openable repo path:
/// - `gitgud(://)?repo/<path>` → strip the leading `/`, safe-decode, and on
///   Windows normalize `/` separators to `\`;
/// - otherwise the element itself if it names an existing directory (plain
///   path argument, `gitgud.exe C:\dev\foo`);
/// - `Err(reason)` for anything else — the caller logs and ignores.
pub fn resolve_open_target(arg: &str) -> Result<String, String> {
    if let Some(uri) = parse_uri(arg) {
        return match uri.cmd.as_str() {
            "repo" => {
                let path = uri.path.strip_prefix('/').unwrap_or(&uri.path);
                let decoded = safe_decode(path);
                if decoded.trim().is_empty() {
                    return Err("gitgud://repo with empty path".to_string());
                }
                Ok(normalize_path(&decoded))
            }
            other => Err(format!("unsupported gitgud uri command: {other:?}")),
        };
    }
    if std::path::Path::new(arg).is_dir() {
        Ok(normalize_path(arg))
    } else {
        Err(format!("not a gitgud uri and not an existing directory: {arg:?}"))
    }
}

#[cfg(windows)]
fn normalize_path(path: &str) -> String {
    path.replace('/', "\\")
}

#[cfg(not(windows))]
fn normalize_path(path: &str) -> String {
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_double_slash_form() {
        let u = parse_uri("gitgud://repo/C:/dev/foo").unwrap();
        assert_eq!(u.cmd, "repo");
        assert_eq!(u.path, "/C:/dev/foo");
    }

    #[test]
    fn parses_single_colon_form() {
        let u = parse_uri("gitgud:repo/C:/dev/foo").unwrap();
        assert_eq!(u.cmd, "repo");
        assert_eq!(u.path, "/C:/dev/foo");
    }

    #[test]
    fn scheme_case_insensitive_cmd_lowercased() {
        let u = parse_uri("GITGUD://REPO/x").unwrap();
        assert_eq!(u.cmd, "repo");
        assert_eq!(u.path, "/x");
    }

    #[test]
    fn foreign_scheme_rejected() {
        assert!(parse_uri("othergit://repo/x").is_none());
        assert!(parse_uri("https://example.com/x").is_none());
        assert!(parse_uri("plain/path").is_none());
    }

    #[test]
    fn query_and_fragment_stripped() {
        let u = parse_uri("gitgud://repo/x?tab=edit#z").unwrap();
        assert_eq!(u.path, "/x");
    }

    #[test]
    fn cmd_only_no_path() {
        let u = parse_uri("gitgud://repo").unwrap();
        assert_eq!(u.cmd, "repo");
        assert_eq!(u.path, "");
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(safe_decode("C%3A/dev/my%20repo"), "C:/dev/my repo");
    }

    #[test]
    fn invalid_escape_falls_back_to_raw() {
        assert_eq!(safe_decode("C:/100%zz"), "C:/100%zz");
        assert_eq!(safe_decode("50%"), "50%");
    }

    #[test]
    fn invalid_utf8_falls_back_to_raw() {
        // %FF is not valid UTF-8 on its own.
        assert_eq!(safe_decode("%FF"), "%FF");
    }

    #[test]
    fn repo_target_strips_slash_and_normalizes() {
        let r = resolve_open_target("gitgud://repo/C:/dev/foo bar").unwrap();
        if cfg!(windows) {
            assert_eq!(r, "C:\\dev\\foo bar");
        } else {
            assert_eq!(r, "C:/dev/foo bar");
        }
    }

    #[test]
    fn unknown_cmd_rejected() {
        assert!(resolve_open_target("gitgud://bogus/x").is_err());
    }

    #[test]
    fn empty_repo_path_rejected() {
        assert!(resolve_open_target("gitgud://repo/").is_err());
    }

    #[test]
    fn plain_directory_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolve_open_target(dir.path().to_str().unwrap()).unwrap();
        assert!(std::path::Path::new(&r).is_dir());
    }

    #[test]
    fn plain_non_directory_rejected() {
        assert!(resolve_open_target("C:/definitely/not/here").is_err());
    }
}
