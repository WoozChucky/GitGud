//! Per-line blame (Phase 6 part 6b). Parses
//! `git blame --line-porcelain` output — the format is stable and
//! probe-verified against git 2.56.1:
//!
//! ```text
//! <oid> <src-line> <final-line> [hunk-size]
//! author <name>
//! author-mail <email>
//! author-time <unix>
//! author-tz <tz>
//! committer <name>
//! committer-mail <email>
//! committer-time <unix>
//! committer-tz <tz>
//! summary <text>
//! [boundary]
//! filename <path>
//! [previous <oid> <filename>]
//! \t<raw content line>
//! ```
//!
//! The content line always carries one leading TAB (an empty line is a
//! lone TAB), so it can never be confused with a field line.

use std::path::Path;

use crate::executor::{GitError, GitExecutor};

/// One blamed line. `content` is byte-verbatim minus the format's single
/// leading TAB (`\r` of CRLF files included).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BlameLine {
    pub oid: String,
    pub src_line: usize,
    pub line: usize,
    pub author: String,
    pub author_mail: String,
    pub author_time: i64,
    pub summary: String,
    pub content: String,
    /// Boundary commit (shallow clone edge): no further history walked.
    pub boundary: bool,
}

/// Field keys whose value rides on the same line (`key value`).
const VALUE_KEYS: [&str; 10] = [
    "author",
    "author-mail",
    "author-time",
    "author-tz",
    "committer",
    "committer-mail",
    "committer-time",
    "committer-tz",
    "summary",
    "filename",
];

fn is_hex40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A block under construction, from its header line until its content
/// line closes it.
struct Partial {
    oid: String,
    src_line: usize,
    line: usize,
    author: String,
    author_mail: String,
    author_time: Option<i64>,
    summary: String,
    boundary: bool,
}

impl Partial {
    fn finish(self, content: String) -> Result<BlameLine, String> {
        Ok(BlameLine {
            oid: self.oid,
            src_line: self.src_line,
            line: self.line,
            author: self.author,
            author_mail: self.author_mail,
            author_time: self.author_time.ok_or("missing author-time")?,
            summary: self.summary,
            content,
            boundary: self.boundary,
        })
    }
}

/// Parse `git blame --line-porcelain` output. Byte-exact on `\n` (one
/// trailing newline dropped, same rule as
/// [`crate::ops::diff::parse_file_diff`]). `Err` on structurally invalid
/// input (missing fields, bad numbers, truncated block).
pub fn parse_blame_porcelain(text: &str) -> Result<Vec<BlameLine>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let text = text.strip_suffix('\n').unwrap_or(text);
    let mut lines = Vec::new();
    let mut cur: Option<Partial> = None;

    for raw in text.split('\n') {
        // Content line: always TAB-prefixed (an empty
        // blamed line is a lone TAB, a tab-leading file line carries
        // two), so it can never be confused with a field line. Strip
        // exactly one leading TAB; the rest is byte-verbatim.
        if let Some(content) = raw.strip_prefix('\t') {
            let partial = cur.take().ok_or_else(|| format!("content outside block: {raw:?}"))?;
            lines.push(partial.finish(content.to_string())?);
            continue;
        }

        // Valueless flags — single tokens, must not fall into the
        // header/field parsing below. `previous` actually carries
        // `<oid> <filename>` (rename-move marker); matched by prefix so
        // both the bare and valued forms are accepted, and v1 ignores
        // its semantics either way.
        match raw {
            "boundary" => {
                let p = cur.as_mut().ok_or_else(|| format!("flag outside block: {raw:?}"))?;
                p.boundary = true;
                continue;
            }
            _ => {
                if raw == "previous" || raw.starts_with("previous ") {
                    cur.as_mut().ok_or_else(|| format!("flag outside block: {raw:?}"))?;
                    continue;
                }
            }
        }

        // Header line: `<oid> <src-line> <final-line> [hunk-size]`.
        let mut it = raw.split(' ');
        if let (Some(first), Some(src), Some(fin)) = (it.next(), it.next(), it.next()) {
            if is_hex40(first) {
                if cur.is_some() {
                    return Err("blame block missing content line".to_string());
                }
                cur = Some(Partial {
                    oid: first.to_string(),
                    src_line: src.parse().map_err(|_| format!("bad src line in {raw:?}"))?,
                    line: fin.parse().map_err(|_| format!("bad line number in {raw:?}"))?,
                    author: String::new(),
                    author_mail: String::new(),
                    author_time: None,
                    summary: String::new(),
                    boundary: false,
                });
                continue;
            }
        }

        // Field line: `key value`.
        let (key, value) =
            raw.split_once(' ').ok_or_else(|| format!("unexpected blame output line: {raw:?}"))?;
        if !VALUE_KEYS.contains(&key) {
            return Err(format!("unexpected blame output line: {raw:?}"));
        }
        let p = cur.as_mut().ok_or_else(|| format!("field outside block: {raw:?}"))?;
        match key {
            "author" => p.author = value.to_string(),
            "author-mail" => {
                p.author_mail = value.trim_matches(|c| c == '<' || c == '>').to_string();
            }
            "author-time" => {
                p.author_time = Some(value.parse().map_err(|_| format!("bad author-time in {raw:?}"))?);
            }
            "summary" => p.summary = value.to_string(),
            // author-tz / committer-* / filename: recorded-but-unused in
            // v1; the caller knows the path.
            _ => {}
        }
    }

    if cur.is_some() {
        return Err("blame output ended mid-block".to_string());
    }
    Ok(lines)
}

/// `git blame --line-porcelain <rev> -- <file>`, lossy-decoded (blame is
/// display-only; binary files emit raw bytes).
pub async fn blame_file(
    exec: &GitExecutor,
    repo: &Path,
    rev: &str,
    file: &str,
) -> Result<Vec<BlameLine>, GitError> {
    let run = exec.run_lossy(repo, &["blame", "--line-porcelain", rev, "--", file]).await?;
    if run.code != Some(0) {
        return Err(GitError::Failed { code: run.code, stderr: run.stderr });
    }
    parse_blame_porcelain(&run.stdout).map_err(|e| GitError::Failed { code: run.code, stderr: e })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// One porcelain block fixture. `line` feeds both the src-line and
    /// final-line header fields (equal unless a test forges a move).
    struct Fixture {
        oid: &'static str,
        line: usize,
        author: &'static str,
        mail: &'static str,
        time: i64,
        summary: &'static str,
        boundary: bool,
        content: &'static str,
    }

    impl Fixture {
        fn render(&self) -> String {
            let mut s = format!("{} {} {}\n", self.oid, self.line, self.line);
            s += &format!(
                "author {}\nauthor-mail <{}>\nauthor-time {}\nauthor-tz +0000\n\
                 committer {}\ncommitter-mail <{}>\ncommitter-time {}\ncommitter-tz +0000\n\
                 summary {}\n",
                self.author, self.mail, self.time, self.author, self.mail, self.time, self.summary
            );
            if self.boundary {
                s += "boundary\n";
            }
            s += "filename f.txt\n";
            s += self.content;
            s += "\n";
            s
        }
    }

    fn two_blocks() -> String {
        let a = Fixture {
            oid: A,
            line: 1,
            author: "Alice",
            mail: "alice@example.com",
            time: 1700000000,
            summary: "first commit",
            boundary: false,
            content: "\thello",
        };
        let b = Fixture {
            oid: B,
            line: 2,
            author: "Carol",
            mail: "carol@example.com",
            time: 1700000002,
            summary: "second",
            boundary: true,
            content: "\tworld",
        };
        a.render() + &b.render()
    }

    #[test]
    fn parses_two_blocks() {
        let lines = parse_blame_porcelain(&two_blocks()).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].oid, A);
        assert_eq!(lines[0].author, "Alice");
        assert_eq!(lines[0].author_mail, "alice@example.com");
        assert_eq!(lines[0].author_time, 1700000000);
        assert_eq!(lines[0].summary, "first commit");
        assert_eq!(lines[0].content, "hello");
        assert!(!lines[0].boundary);
        assert_eq!(lines[1].oid, B);
        assert_eq!(lines[1].src_line, 2);
        assert_eq!(lines[1].line, 2);
        assert_eq!(lines[1].content, "world");
        assert!(lines[1].boundary);
    }

    #[test]
    fn hunk_size_field_is_ignored() {
        // Real output carries a 4th header field on a hunk's first line.
        let text = two_blocks().replace(&format!("{A} 1 1\n"), &format!("{A} 1 1 2\n"));
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].line, 1);
    }

    #[test]
    fn empty_line_is_lone_tab() {
        let text = two_blocks().replace("\thello", "\t");
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines[0].content, "");
    }

    #[test]
    fn tab_leading_content_keeps_one_tab() {
        let text = two_blocks().replace("\thello", "\t\ttabbed");
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines[0].content, "\ttabbed");
    }

    #[test]
    fn crlf_bytes_survive() {
        let text = two_blocks().replace("\thello", "\tline\r");
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines[0].content, "line\r");
    }

    #[test]
    fn content_looking_like_a_field_is_safe() {
        // Content always carries the leading TAB, so even a field-shaped
        // body line parses as content.
        let text = two_blocks().replace("\thello", "\tauthor Mallory");
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines[0].content, "author Mallory");
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn summary_containing_field_words() {
        let text = two_blocks().replace("summary first commit", "summary author mail boundary");
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines[0].summary, "author mail boundary");
    }

    #[test]
    fn previous_field_with_value_is_ignored() {
        // Real git emits `previous <oid> <filename>` for rename-move
        // lines (git 2.56 probe); v1 ignores it but must not choke.
        let text = two_blocks().replace(
            "filename f.txt\n\thello",
            "previous aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa f.txt\nfilename f.txt\n\thello",
        );
        let lines = parse_blame_porcelain(&text).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].content, "hello");
    }

    #[test]
    fn malformed_inputs_rejected() {
        assert!(parse_blame_porcelain("").unwrap().is_empty());
        assert!(parse_blame_porcelain("not a header\n").is_err());
        // Block missing its content line: stop right after `filename`.
        let full = two_blocks();
        let cut = full.rfind("filename f.txt\n").unwrap() + "filename f.txt\n".len();
        assert!(parse_blame_porcelain(&full[..cut]).is_err());
        // Bad number.
        assert!(
            parse_blame_porcelain(&two_blocks().replace(&format!("{A} 1 1"), &format!("{A} 1 x"))).is_err()
        );
        // Field before any header.
        assert!(parse_blame_porcelain("author Alice\n").is_err());
    }
}
