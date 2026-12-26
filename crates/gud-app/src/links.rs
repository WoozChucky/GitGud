//! What a start of GitGud is asked to open, as a folder or as a `gitgud://`
//! link, and telling Windows who opens such links. A URI is split into
//! `{cmd, path}`; for the `repo` command on Windows the leading `/` is stripped
//! and the path safely decoded. Hand-rolled to keep the dependency graph lean.

use std::path::Path;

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

/// The link that opens exactly `target`, whatever characters it has and whether
/// or not it is there.
pub(crate) fn uri(target: &str) -> String {
    let mut uri = format!("{SCHEME}://repo/");
    for byte in target.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => uri.push(byte.into()),
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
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
///   path argument, `gitgud.exe C:\dev\foo`), seen from the folder `cwd`;
/// - `Err(reason)` for anything else — the caller logs and ignores.
pub fn resolve_open_target(arg: &str, cwd: &Path) -> Result<String, String> {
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
    // Without a folder to start from, it would be looked up from ours. An empty
    // argument would be `cwd` itself.
    let path = cwd.join(arg);
    match std::path::absolute(&path) {
        Ok(folder) if !arg.is_empty() && path.is_absolute() && folder.is_dir() => {
            Ok(normalize_path(&folder.to_string_lossy()))
        }
        _ => Err(format!("not a gitgud uri and not an existing directory: {arg:?}")),
    }
}

/// The repositories the arguments of a start ask for. Anything else is only
/// logged.
pub fn open_targets(args: Vec<String>, cwd: &Path) -> Vec<String> {
    let target = |arg: String| {
        let target = resolve_open_target(&arg, cwd);
        target.inspect_err(|reason| eprintln!("GitGud: ignoring launch argument: {reason}")).ok()
    };
    args.into_iter().filter_map(target).collect()
}

/// Makes the GitGud in `folder` the one that opens `gitgud://` links of the
/// current user. Written at every start, so that it stays right when GitGud
/// was moved. GitGud works without it, so a failure is only logged.
#[cfg(windows)]
pub fn register(folder: &Path) {
    const KEY: &str = r"Software\Classes\gitgud";
    const COMMAND: &str = r"shell\open\command";
    let current = winreg::HKCU
        .open_subkey(KEY)
        .and_then(|key| key.open_subkey(COMMAND))
        .and_then(|key| key.get_value::<String, _>(""));
    let Some(command) = opened_by(folder, current.ok().as_deref()) else { return };
    let result = (|| -> std::io::Result<()> {
        let (root, _) = winreg::HKCU.create_subkey(KEY)?;
        root.set_value("", &"URL:GitGud")?;
        // The empty `URL Protocol` value is what makes Explorer/browser
        // treat the scheme as a URL protocol.
        root.set_value("URL Protocol", &"")?;
        root.create_subkey(COMMAND)?.0.set_value("", &command)
    })();
    if let Err(e) = result {
        eprintln!("GitGud: gitgud:// protocol registration failed: {e}");
    }
}

#[cfg(not(windows))]
pub fn register(_: &Path) {}

/// The command that opens links with the GitGud in `folder`, always through its
/// main program. `None` when that is not its business: a copy that was built
/// from source leaves links to another GitGud that is there.
#[cfg_attr(not(windows), allow(dead_code))]
fn opened_by(folder: &Path, current: Option<&str>) -> Option<String> {
    let program = folder.join("gitgud.exe");
    let other = current
        .and_then(|command| command.strip_prefix('"')?.split_once('"'))
        .map(|(other, _)| Path::new(other))
        .filter(|other| *other != program && other.is_file());
    let installed = folder.join("uninstall.exe").is_file();
    (installed || other.is_none()).then(|| format!("\"{}\" \"%1\"", program.display()))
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
        let r = resolve_open_target("gitgud://repo/C:/dev/foo bar", Path::new("C:/")).unwrap();
        if cfg!(windows) {
            assert_eq!(r, "C:\\dev\\foo bar");
        } else {
            assert_eq!(r, "C:/dev/foo bar");
        }
    }

    #[test]
    fn unknown_cmd_rejected() {
        assert!(resolve_open_target("gitgud://bogus/x", Path::new("C:/")).is_err());
    }

    #[test]
    fn empty_repo_path_rejected() {
        assert!(resolve_open_target("gitgud://repo/", Path::new("C:/")).is_err());
    }

    #[test]
    fn plain_directory_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolve_open_target(dir.path().to_str().unwrap(), Path::new("C:/")).unwrap();
        assert!(std::path::Path::new(&r).is_dir());
    }

    #[test]
    fn a_relative_folder_is_seen_from_the_given_one() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let open = |arg: &str, cwd: &Path| resolve_open_target(arg, cwd).ok();
        assert_eq!(open("one", dir.path()), Some(one.display().to_string()));
        assert_eq!(open(&two.display().to_string(), &one), Some(two.display().to_string()));
        if cfg!(windows) {
            assert_eq!(open(".", &one), Some(one.display().to_string()));
            assert_eq!(open("../two", &one), Some(two.display().to_string()));
        }
        assert_eq!(open("", &one), None, "nothing is not the folder itself");
        // `src` is there, but only seen from the folder of this test.
        assert_eq!([open("src", &one), open("src", Path::new(""))], [None, None]);
    }

    #[test]
    fn a_copy_from_source_leaves_links_to_another_gitgud() {
        let dir = tempfile::tempdir().unwrap();
        let (mine, other) = (dir.path().join("mine"), dir.path().join("other"));
        for folder in [&mine, &other] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("gitgud.exe"), "").unwrap();
        }
        let command = |folder: &Path| format!("\"{}\" \"%1\"", folder.join("gitgud.exe").display());
        let (to_mine, to_other) = (command(&mine), command(&other));
        for current in [None, Some("nonsense"), Some(&*to_mine), Some(&*command(&dir.path().join("gone")))] {
            assert_eq!(opened_by(&mine, current).as_ref(), Some(&to_mine), "{current:?}");
        }
        assert_eq!(opened_by(&mine, Some(&to_other)), None);
        // An installed one is what the user wants links to open with.
        std::fs::write(mine.join("uninstall.exe"), "").unwrap();
        assert_eq!(opened_by(&mine, Some(&to_other)), Some(to_mine));
    }

    #[test]
    fn plain_non_directory_rejected() {
        assert!(resolve_open_target("C:/definitely/not/here", Path::new("C:/")).is_err());
    }
}
