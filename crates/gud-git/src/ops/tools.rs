//! External merge/diff tool hooks (Phase 6 part 6c).
//!
//! GitGud honours gitconfig (`merge.tool`/`merge.guitool` +
//! `mergetool.<name>.cmd`, `diff.tool`/`diff.guitool` +
//! `difftool.<name>.cmd`) plus a Settings override (tool name or program
//! path). **GitGud expands the `$LOCAL`/`$REMOTE`/`$BASE`/`$MERGED`
//! placeholders and spawns the tool itself — it never shells out through
//! `git mergetool`**: a probe showed git's Windows mergetool mangles nested
//! `cmd /C` quoting inside cmd-template values. Launch is
//! fire-and-forget, so `mergetool.keepBackup`/`trustExitCode` are moot
//! (documented deviation).
//!
//! Windows spawn facts (rustc 1.100.1 std source):
//! - std detects `.bat`/`.cmd` programs (`resolve_exe` + batch check) and
//!   wraps them in cmd.exe with batch-aware quoting — a spaced `.cmd` path
//!   spawns fine directly. Do NOT hand-roll `cmd /C "spaced prog"`: cmd's
//!   strip-first-and-last-quote rule truncates the program at the first
//!   space.
//! - Bare names only get `.exe` appended by the PATH search; `.cmd` shims
//!   (the `code` case) need an explicit PATH scan — the app does that
//!   before spawning (see `LaunchPlan`).
//! - `CREATE_NO_WINDOW` works on direct `.cmd` spawns and suppresses the
//!   console flash without affecting the tool's own GUI window.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::executor::{GitError, GitExecutor};

/// Which tool family a launch serves (drives config keys + template shape).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Merge,
    Diff,
}

/// A parsed, placeholder-expanded tool command, ready for the app to
/// resolve + spawn. `program` is the raw template token (bare name or
/// path): the app resolves bare names against PATH (`.exe`/`.cmd`/`.bat`/
/// `.com`) and spawns; std handles `.cmd` wrapping.
#[derive(Debug, Clone, Serialize)]
pub struct LaunchPlan {
    /// Program token from the template (name or path, quotes stripped).
    pub program: String,
    /// Expanded arguments (placeholder values already substituted).
    pub args: Vec<String>,
    /// Human-readable tool name/program for the launch toast.
    pub label: String,
    /// Set when `program` is cmd and gets files: start it with this instead
    /// of `args`.
    pub cmd: Option<CmdLine>,
}

/// What follows `cmd` on its command line, to be passed on as it is. The files
/// are in environment variables and always between quotes, so that nothing in
/// their names, such as `&` or `%`, means something to cmd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CmdLine {
    pub line: String,
    pub variables: Vec<(String, String)>,
}

/// Which sides a diff launch compares (the 6d UI picks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffMode {
    /// Worktree file vs index blob (`git difftool` shape). `$LOCAL` = the
    /// worktree path as-is, `$REMOTE` = the index blob (temp).
    WorktreeVsIndex,
    /// HEAD blob vs index blob (`git difftool --cached` shape). Both sides
    /// materialised to temps; a missing HEAD side (file added since HEAD)
    /// yields an empty argument, matching merge's missing-stage rule.
    HeadVsIndex,
}

// ---------------------------------------------------------------------------
// Pure template logic (unit-tested below)
// ---------------------------------------------------------------------------

/// Expand `$NAME` placeholders (longest ASCII name run) and `$$` → `$`.
/// Unknown names stay **literal** — that surfaces template typos instead
/// of silently emptying an argument. Empty values expand to the empty
/// string (missing stage → `""`, matching `git mergetool`).
pub fn expand_placeholders(tpl: &str, vars: &[(&str, &str)]) -> String {
    let b = tpl.as_bytes();
    let mut out = String::with_capacity(tpl.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            if i + 1 < b.len() && b[i + 1] == b'$' {
                out.push('$');
                i += 2;
                continue;
            }
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
            if j > i + 1 {
                let name = &tpl[i + 1..j];
                if let Some((_, val)) = vars.iter().find(|(n, _)| *n == name) {
                    out.push_str(val);
                    i = j;
                    continue;
                }
            }
            // `$` alone or `$unknown`: keep literal.
            out.push('$');
            i += 1;
            continue;
        }
        let c = tpl[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Tokenize a command line: whitespace splits; `"`/`'` group and are
/// stripped (no escape processing inside — templates quote with `"..."`,
/// never `\"`). Expansion happens BEFORE this, so `"$LOCAL"` with a spaced
/// path stays one token. Unbalanced quote or empty template → `None`
/// (reject rather than guess). Returns `(program, args)`.
pub fn parse_cmd_template(tpl: &str) -> Option<(String, Vec<String>)> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    for c in tpl.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    has = true;
                } else if c.is_whitespace() {
                    if has {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                } else {
                    cur.push(c);
                    has = true;
                }
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if has {
        out.push(cur);
    }
    let mut it = out.into_iter();
    let program = it.next()?;
    Some((program, it.collect()))
}

/// Override heuristic: a value is a program path when it carries
/// a separator or a known executable extension; anything else is a tool
/// NAME resolved via `mergetool.<name>.cmd` / `difftool.<name>.cmd`.
pub fn looks_like_program(s: &str) -> bool {
    if s.contains('\\') || s.contains('/') {
        return true;
    }
    Path::new(s)
        .extension()
        .map(|e| matches!(e.to_string_lossy().to_ascii_lowercase().as_ref(), "exe" | "cmd" | "bat" | "com"))
        .unwrap_or(false)
}

/// The shipped template convention for program-path overrides: the program
/// is quoted so spaced paths survive tokenizing, followed by the standard
/// placeholders for the tool kind.
fn convention_template(kind: ToolKind, prog: &str) -> String {
    match kind {
        ToolKind::Merge => format!("\"{prog}\" \"$LOCAL\" \"$REMOTE\" \"$BASE\" \"$MERGED\""),
        ToolKind::Diff => format!("\"{prog}\" \"$LOCAL\" \"$REMOTE\""),
    }
}

/// `git config --get <key>`: `Some(value)` on rc 0 (trailing newline
/// trimmed), `None` on rc 1 (key absent — probed), `Err` on any other
/// failure. Values round-trip verbatim (spaces, `$LOCAL`, quotes intact —
/// probed against git 2.56).
pub async fn config_get(exec: &GitExecutor, repo: &Path, key: &str) -> Result<Option<String>, GitError> {
    let run = exec.run(repo, &["config", "--get", key]).await?;
    match run.code {
        Some(0) => Ok(Some(run.stdout.trim_end_matches(['\n', '\r']).to_string())),
        Some(1) => Ok(None),
        _ => Err(GitError::Failed { code: run.code, stderr: run.stderr }),
    }
}

/// Resolve a tool template + label. First hit wins:
/// 1. `tool_override` — program path → convention template; name →
///    `<prefix>.<name>.cmd` (missing = actionable error).
/// 2. `<family>.guitool` → name lookup (gitconfig docs: GUI tools prefer
///    guitool).
/// 3. `<family>.tool` → name lookup.
/// 4. None → `Err` with configuration guidance.
///
/// Mirrors git: when a named tool is selected but its `.cmd` is missing,
/// that is an error — no silent fallthrough to the other key.
async fn resolve_template(
    exec: &GitExecutor,
    repo: &Path,
    tool_override: Option<&str>,
    kind: ToolKind,
) -> Result<(String, String), GitError> {
    let (guitool_key, tool_key, prefix) = match kind {
        ToolKind::Merge => ("merge.guitool", "merge.tool", "mergetool"),
        ToolKind::Diff => ("diff.guitool", "diff.tool", "difftool"),
    };

    if let Some(ov) = tool_override.map(str::trim).filter(|s| !s.is_empty()) {
        if looks_like_program(ov) {
            return Ok((convention_template(kind, ov), ov.to_string()));
        }
        let cmd = config_get(exec, repo, &format!("{prefix}.{ov}.cmd")).await?;
        return match cmd {
            Some(cmd) => Ok((cmd, ov.to_string())),
            None => Err(GitError::Tool(format!(
                "no `{prefix}.{ov}.cmd` in git config — define one (git config {prefix}.{ov}.cmd \"...\"), or use a program path instead of a name"
            ))),
        };
    }

    for key in [guitool_key, tool_key] {
        let Some(name) =
            config_get(exec, repo, key).await?.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        else {
            continue;
        };
        let cmd = config_get(exec, repo, &format!("{prefix}.{name}.cmd")).await?;
        return match cmd {
            Some(cmd) => Ok((cmd, name)),
            None => Err(GitError::Tool(format!(
                "`{key}` names tool `{name}` but `{prefix}.{name}.cmd` is not set in git config"
            ))),
        };
    }

    Err(GitError::Tool(match kind {
        ToolKind::Merge => "no merge tool configured — pick one in Settings → General → External tools, or set git config merge.guitool / merge.tool + mergetool.<name>.cmd".to_string(),
        ToolKind::Diff => "no diff tool configured — pick one in Settings → General → External tools, or set git config diff.guitool / diff.tool + difftool.<name>.cmd".to_string(),
    }))
}

/// Expand + tokenize in one step; unparseable templates become a
/// `GitError::Tool` carrying the raw template.
fn build_plan(template: &str, vars: &[(&str, &str)], label: String) -> Result<LaunchPlan, GitError> {
    let unreadable =
        || GitError::Tool(format!("could not parse tool command (unbalanced quote?): {template}"));
    if let Some((program, words)) = parse_cmd_template(template).filter(|(program, _)| is_cmd(program)) {
        let args = words.iter().map(|word| expand_placeholders(word, vars)).collect();
        return Ok(LaunchPlan { program, args, label, cmd: cmd_line(&words, vars)? });
    }
    let (program, args) = parse_cmd_template(&expand_placeholders(template, vars)).ok_or_else(unreadable)?;
    if is_cmd(&program) {
        return Err(unreadable()); // only a quote in a file's name completed it
    }
    Ok(LaunchPlan { program, args, label, cmd: None })
}

fn is_cmd(program: &str) -> bool {
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("cmd.exe")
}

/// The command line for the `words` after `cmd`, or None when no file is in
/// them. `&&` or `>` in the template keep their meaning.
fn cmd_line(words: &[String], vars: &[(&str, &str)]) -> Result<Option<CmdLine>, GitError> {
    // One character stands for each file until it is known what is around it.
    let marks: Vec<String> = (1..=vars.len()).map(|n| char::from(n as u8).to_string()).collect();
    let marked: Vec<(&str, &str)> =
        vars.iter().zip(&marks).map(|((name, _), m)| (*name, m.as_str())).collect();
    let words: Vec<String> = words.iter().map(|word| expand_placeholders(word, &marked)).collect();
    let used = |mark: &String| words.iter().any(|word| word.contains(mark.as_str()));
    let files: Vec<(&str, &str)> =
        vars.iter().zip(&marks).filter(|(_, m)| used(m)).map(|(v, _)| *v).collect();
    if files.is_empty() {
        return Ok(None);
    }
    // Windows has no such files, but Git can know them from other systems.
    if let Some((_, file)) =
        files.iter().find(|(_, file)| file.contains(|c: char| c == '"' || c.is_control()))
    {
        return Err(GitError::Tool(format!("cmd cannot be given a file with this name: {file}")));
    }

    // The command starts after `/C` or `/K`, which may follow other switches.
    let start = words.iter().position(|word| {
        let word = word.to_ascii_lowercase();
        word.starts_with('/') && word.ends_with(['c', 'k', 'r'])
    });
    let (switches, command) = words.split_at(start.map_or(0, |switch| switch + 1));
    let command: Vec<String> = command
        .iter()
        .enumerate()
        .map(|(n, word)| {
            let blank = word.is_empty() || word.contains([' ', '\t']);
            // The whole command may be one word, like "copy $LOCAL $MERGED".
            let whole = n == 0 && start.is_some() && !is_file_of_program(word);
            if !blank || whole || word.contains('"') {
                return word.clone();
            }
            // As programs expect it: a backslash must not escape the quote.
            let backslashes = word.len() - word.trim_end_matches('\\').len();
            format!("\"{word}{}\"", "\\".repeat(backslashes))
        })
        .collect();

    let mut line = String::new();
    let mut quoted = false;
    for c in command.join(" ").chars() {
        let Some((name, file)) = vars.get((c as usize).wrapping_sub(1)) else {
            quoted ^= c == '"';
            line.push(c);
            continue;
        };
        // An empty variable does not exist, and would not be filled in.
        let file = if file.is_empty() { String::new() } else { format!("%GITGUD_{name}%") };
        line.push_str(&if quoted { file } else { format!("\"{file}\"") });
    }
    // cmd removes the outer pair of quotes.
    if start.is_some() {
        line = format!("{} \"{line}\"", switches.join(" "));
    }
    let variables = files.iter().map(|(name, file)| (format!("GITGUD_{name}"), file.to_string())).collect();
    Ok(Some(CmdLine { line, variables }))
}

/// Also without its extension, like cmd looks for it.
fn is_file_of_program(word: &str) -> bool {
    ["", ".exe", ".cmd", ".bat", ".com"]
        .iter()
        .any(|extension| Path::new(&format!("{word}{extension}")).is_file())
}

// ---------------------------------------------------------------------------
// Temp materialisation
// ---------------------------------------------------------------------------

fn tools_temp_root() -> PathBuf {
    std::env::temp_dir().join("gitgud-tools")
}

/// Best-effort delete of launch temp dirs older than 24 h (called at the
/// start of every launch; failures are ignored — cleanup must never break
/// a launch).
fn prune_tools_temp() {
    let Ok(entries) = std::fs::read_dir(tools_temp_root()) else {
        return;
    };
    let cutoff = std::time::Duration::from_secs(24 * 60 * 60);
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        let aged = now.duration_since(modified).map(|age| age > cutoff).unwrap_or(false);
        if aged {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn new_tools_dir() -> Result<PathBuf, GitError> {
    let dir = tools_temp_root().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).map_err(GitError::Io)?;
    Ok(dir)
}

/// Extract one blob (`:N:path` stage, `:path` index, `HEAD:path`) to
/// `dir/<stem><ext?>` via the byte-safe `run_bytes` (blobs can be binary —
/// `run`'s strict UTF-8 and `run_lossy`'s U+FFFD both corrupt them).
/// `missing_ok` maps a non-zero exit (stage/side absent, rc 128 — probed)
/// to `Ok(None)`; otherwise it is a real `Failed` error.
async fn blob_to_temp(
    exec: &GitExecutor,
    repo: &Path,
    spec: &str,
    dir: &Path,
    stem: &str,
    rel_path: &str,
    missing_ok: bool,
) -> Result<Option<PathBuf>, GitError> {
    let (code, bytes, err) = exec.run_bytes(repo, &["cat-file", "-p", spec]).await?;
    if code != Some(0) {
        if missing_ok {
            return Ok(None);
        }
        return Err(GitError::Failed { code, stderr: format!("git cat-file -p {spec}: {err}") });
    }
    let name = match Path::new(rel_path).extension() {
        Some(ext) => format!("{stem}.{}", ext.to_string_lossy()),
        None => stem.to_string(),
    };
    let dest = dir.join(name);
    std::fs::write(&dest, &bytes).map_err(GitError::Io)?;
    Ok(Some(dest))
}

fn path_str(p: &Option<PathBuf>) -> String {
    p.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Launchers
// ---------------------------------------------------------------------------

/// Build the merge-tool launch plan for one conflicted file: materialise
/// the stage blobs that exist (AA conflicts have only stages 2/3 — probed;
/// stage presence comes from `ls-files -u -z`, never from probing
/// cat-file), then expand `$LOCAL`(ours) `$REMOTE`(theirs) `$BASE`(base,
/// empty when absent) `$MERGED`(the real worktree path — conflict markers
/// intact; the tool writes the resolution there).
pub async fn merge_tool_launch(
    exec: &GitExecutor,
    repo: &Path,
    tool_override: Option<&str>,
    rel_path: &str,
) -> Result<LaunchPlan, GitError> {
    let (template, label) = resolve_template(exec, repo, tool_override, ToolKind::Merge).await?;
    prune_tools_temp();
    let dir = new_tools_dir()?;

    // `git ls-files -u -z`: `<mode> SP <oid> SP <stage> TAB <path> NUL`.
    let run = exec.run_ok(repo, &["ls-files", "-u", "-z"]).await?;
    let mut stages = [false; 3];
    for rec in run.stdout.split('\0') {
        let Some((left, path)) = rec.split_once('\t') else { continue };
        if path != rel_path {
            continue;
        }
        let mut it = left.split(' ');
        let _mode = it.next();
        let _oid = it.next();
        if let Some(stage) = it.next().and_then(|s| s.parse::<usize>().ok()) {
            if (1..=3).contains(&stage) {
                stages[stage - 1] = true;
            }
        }
    }

    let mut slots: [Option<PathBuf>; 3] = [None, None, None];
    for (i, stem) in ["base", "ours", "theirs"].into_iter().enumerate() {
        if !stages[i] {
            continue;
        }
        let spec = format!(":{}:{rel_path}", i + 1);
        slots[i] = blob_to_temp(exec, repo, &spec, &dir, stem, rel_path, false).await?;
    }

    let local = path_str(&slots[1]);
    let remote = path_str(&slots[2]);
    let base = path_str(&slots[0]);
    let merged = repo.join(rel_path).to_string_lossy().into_owned();
    build_plan(
        &template,
        &[
            ("LOCAL", local.as_str()),
            ("REMOTE", remote.as_str()),
            ("BASE", base.as_str()),
            ("MERGED", merged.as_str()),
        ],
        label,
    )
}

/// Build the diff-tool launch plan (machinery for 6d's UI).
/// `$LOCAL` = the current side (worktree path for `WorktreeVsIndex`, index
/// blob temp for `HeadVsIndex`), `$REMOTE` = the compared side materialised
/// to a temp. A side that does not exist yields an empty argument.
pub async fn diff_tool_launch(
    exec: &GitExecutor,
    repo: &Path,
    tool_override: Option<&str>,
    rel_path: &str,
    mode: DiffMode,
) -> Result<LaunchPlan, GitError> {
    let (template, label) = resolve_template(exec, repo, tool_override, ToolKind::Diff).await?;
    prune_tools_temp();
    let dir = new_tools_dir()?;

    let (local, remote) = match mode {
        DiffMode::WorktreeVsIndex => {
            let r = blob_to_temp(exec, repo, &format!(":{rel_path}"), &dir, "remote", rel_path, true).await?;
            (repo.join(rel_path).to_string_lossy().into_owned(), path_str(&r))
        }
        DiffMode::HeadVsIndex => {
            let l = blob_to_temp(exec, repo, &format!(":{rel_path}"), &dir, "local", rel_path, true).await?;
            // HEAD side may be absent (file added since HEAD) -> "".
            let r =
                blob_to_temp(exec, repo, &format!("HEAD:{rel_path}"), &dir, "remote", rel_path, true).await?;
            (path_str(&l), path_str(&r))
        }
    };
    build_plan(&template, &[("LOCAL", local.as_str()), ("REMOTE", remote.as_str())], label)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- expand_placeholders ----

    #[test]
    fn expand_substitutes_known_vars() {
        let out = expand_placeholders(
            r#""$LOCAL" -> "$REMOTE" (base: $BASE) => $MERGED"#,
            &[("LOCAL", "l"), ("REMOTE", "r"), ("BASE", "b"), ("MERGED", "m")],
        );
        assert_eq!(out, r#""l" -> "r" (base: b) => m"#);
    }

    #[test]
    fn expand_dollar_dollar_is_literal_dollar() {
        // `$$` -> `$`, then the following text is literal (not re-scanned).
        assert_eq!(expand_placeholders("a$$b $$LOCAL", &[("LOCAL", "L")]), "a$b $LOCAL");
    }

    #[test]
    fn expand_unknown_var_stays_literal() {
        assert_eq!(expand_placeholders("x$UNKNOWNy", &[("LOCAL", "L")]), "x$UNKNOWNy");
    }

    #[test]
    fn expand_empty_value_is_empty_string() {
        // Missing stage -> "" (git mergetool parity).
        assert_eq!(expand_placeholders("[$BASE]", &[("BASE", "")]), "[]");
    }

    #[test]
    fn expand_longest_name_run_wins() {
        // `$LOCALX` must not match `LOCAL` + literal "X".
        assert_eq!(expand_placeholders("$LOCALX", &[("LOCAL", "L")]), "$LOCALX");
        // `_` is part of a name run.
        assert_eq!(expand_placeholders("$FOO_BAR", &[("FOO_BAR", "fb"), ("FOO", "f")]), "fb");
    }

    #[test]
    fn expand_dollar_edge_cases() {
        assert_eq!(expand_placeholders("trailing$", &[("A", "b")]), "trailing$");
        assert_eq!(expand_placeholders("$ not a var", &[]), "$ not a var");
        // Non-ASCII passes through untouched (byte walk + char push).
        assert_eq!(expand_placeholders("héllo $A", &[("A", "w")]), "héllo w");
    }

    // ---- parse_cmd_template ----

    #[test]
    fn tokenize_bare_and_quoted() {
        let (prog, args) = parse_cmd_template(r#"cmd /C copy /Y "a b.txt" 'c.txt'"#).unwrap();
        assert_eq!(prog, "cmd");
        assert_eq!(args, vec!["/C", "copy", "/Y", "a b.txt", "c.txt"]);
    }

    #[test]
    fn tokenize_tabs_and_extra_whitespace() {
        let (prog, args) = parse_cmd_template("  tool \t arg1   arg2  ").unwrap();
        assert_eq!(prog, "tool");
        assert_eq!(args, vec!["arg1", "arg2"]);
    }

    #[test]
    fn tokenize_empty_quoted_token_is_kept() {
        // `""` is an explicit empty argument (a spaced-path slot can be "").
        let (prog, args) = parse_cmd_template(r#"tool "" rest"#).unwrap();
        assert_eq!(prog, "tool");
        assert_eq!(args, vec!["", "rest"]);
    }

    #[test]
    fn tokenize_rejects_unbalanced_and_empty() {
        assert!(parse_cmd_template(r#""unbalanced"#).is_none());
        assert!(parse_cmd_template("  ").is_none());
        assert!(parse_cmd_template("").is_none());
    }

    #[test]
    fn tokenize_no_escape_processing_inside_quotes() {
        // Templates quote with "..." — backslashes are literal path
        // separators, not escapes.
        let (prog, args) = parse_cmd_template(r#""C:\tools\x.exe" "C:\a\b""#).unwrap();
        assert_eq!(prog, r"C:\tools\x.exe");
        assert_eq!(args, vec![r"C:\a\b"]);
    }

    // ---- cmd ----

    #[test]
    fn cmd_gets_files_as_variables_between_quotes() {
        let vars = [("LOCAL", r"C:\t\ours.txt"), ("BASE", ""), ("MERGED", r"C:\r\a&b's.txt")];
        let line = |template: &str| {
            let plan = build_plan(template, &vars, String::new()).unwrap();
            plan.cmd.map(|cmd| cmd.line)
        };
        let copy = r#"/C "copy "%GITGUD_LOCAL%" "%GITGUD_MERGED%"""#;
        assert_eq!(line(r#"cmd /C copy "$LOCAL" "$MERGED""#).as_deref(), Some(copy));
        assert_eq!(line("CMD.exe /C copy $LOCAL $MERGED").as_deref(), Some(copy));
        assert_eq!(line(r#"C:\Windows\System32\cmd.exe /C "copy $LOCAL $MERGED""#).as_deref(), Some(copy));
        assert_eq!(line(r#"cmd /C 'copy "$LOCAL" "$MERGED"'"#).as_deref(), Some(copy));
        assert_eq!(
            line(r#"cmd /d /c tool "--title=the $MERGED" "$BASE" "C:\my dir\" >$MERGED && echo $$"#)
                .as_deref(),
            Some(
                r#"/d /c "tool "--title=the %GITGUD_MERGED%" "" "C:\my dir\\" >"%GITGUD_MERGED%" && echo $""#
            )
        );
        // Without a file in it, it is started like any other program.
        assert_eq!(line("cmd /C echo a&b"), None);

        let plan = build_plan("cmd /C type $MERGED", &vars, String::new()).unwrap();
        let variable = ("GITGUD_MERGED".to_string(), r"C:\r\a&b's.txt".to_string());
        assert_eq!(plan.cmd.unwrap().variables, [variable]);
        assert_eq!(plan.args, ["/C", "type", r"C:\r\a&b's.txt"]);
    }

    #[test]
    fn cmd_does_not_get_a_name_that_ends_its_quotes() {
        for name in ["a\"&calc&\".txt", "a\n&calc"] {
            assert!(build_plan("cmd /C type $LOCAL", &[("LOCAL", name)], String::new()).is_err(), "{name:?}");
            // Only cmd reads it as anything but a name.
            assert!(build_plan("cmd /C ver", &[("LOCAL", name)], String::new()).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn other_programs_get_their_arguments_unchanged() {
        let vars = [("LOCAL", r"C:\t\a&b %OS%.txt")];
        for (template, args) in [
            (r#"tool.exe "$LOCAL""#, vec![r"C:\t\a&b %OS%.txt"]),
            (r#"C:\cmd\tool --file="$LOCAL" /C"#, vec![r"--file=C:\t\a&b %OS%.txt", "/C"]),
            ("tool.cmd $LOCAL", vec![r"C:\t\a&b", "%OS%.txt"]),
        ] {
            let plan = build_plan(template, &vars, String::new()).unwrap();
            assert_eq!((plan.args, plan.cmd), (args.into_iter().map(String::from).collect(), None));
        }
    }

    // ---- looks_like_program ----

    #[test]
    fn program_heuristic() {
        assert!(looks_like_program(r"C:\tools\kdiff3.exe"));
        assert!(looks_like_program("C:/tools/kdiff3"));
        assert!(looks_like_program("tool.bat"));
        assert!(looks_like_program("tool.CMD")); // case-insensitive
        assert!(looks_like_program(r"relative\path"));
        assert!(!looks_like_program("kdiff3"));
        assert!(!looks_like_program("p4merge"));
        assert!(!looks_like_program("vim"));
    }

    // ---- convention templates ----

    #[test]
    fn convention_templates_parse_with_all_slots() {
        let tpl = convention_template(ToolKind::Merge, r"C:\Program Files\tool.exe");
        let (prog, args) = parse_cmd_template(&tpl).unwrap();
        assert_eq!(prog, r"C:\Program Files\tool.exe");
        assert_eq!(args.len(), 4);
        let tpl = convention_template(ToolKind::Diff, "mytool");
        let (prog, args) = parse_cmd_template(&tpl).unwrap();
        assert_eq!(prog, "mytool");
        assert_eq!(args.len(), 2);
    }
}
