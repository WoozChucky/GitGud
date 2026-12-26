//! Programs outside GitGud: editors, terminals, the browser, merge and diff
//! tools.

use std::path::PathBuf;

use gud_git::ops;
use gud_terminal::ShellCandidate;
use serde::{Deserialize, Serialize};

use crate::Core;

/// What the repo header's ⋯ menu can launch for a repo.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalTarget {
    Editor,
    Terminal,
    Explorer,
}

#[derive(Serialize)]
pub struct ShellList {
    pub default: Option<String>,
    pub candidates: Vec<ShellCandidate>,
}

/// Shell-picker data: what "Auto" resolves to now, plus the candidate list.
pub fn list_shells() -> Result<ShellList, String> {
    Ok(ShellList { default: gud_terminal::default_shell(), candidates: gud_terminal::shell_candidates() })
}

/// Open a URL in the system browser (branch-drag "Push … and start a pull
/// request", links in answers and settings). http(s) only — this must never
/// become a general program launcher.
pub fn open_in_browser(url: String) -> Result<(), String> {
    // A test shows nobody a page, and hears what would have been refused.
    let open = |url: &str| match cfg!(feature = "test-hosts") {
        true => gud_terminal::web_address(url).map(|_| ()),
        false => gud_terminal::open_url(url),
    };
    open(&url).map_err(|e| format!("cannot open the browser: {e}"))
}

fn spawn_external_editor(editor: &str, path: &std::path::Path) -> Result<(), String> {
    gud_terminal::open_in_editor(editor, path).map_err(|e| format!("failed to launch {editor}: {e}"))
}

fn spawn_external_terminal(shell: &str, path: &std::path::Path) -> Result<(), String> {
    gud_terminal::open_terminal(shell, path).map_err(|e| format!("failed to launch {shell}: {e}"))
}

/// Resolve a tool program token for spawning: a path (absolute
/// or containing a separator) is used as-is; a bare name is scanned
/// against PATH across executable extensions — CreateProcess only appends
/// `.exe`, so `.cmd`/`.bat` shims (the common shape for Windows git
/// tools) need the explicit scan.
fn resolve_tool_program(program: &str) -> Result<String, String> {
    let p = std::path::Path::new(program);
    if p.is_absolute() || program.contains('/') || program.contains('\\') {
        return if p.is_file() {
            Ok(program.to_string())
        } else {
            Err(format!("merge/diff tool not found: {program}"))
        };
    }
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_var) {
        for ext in ["exe", "cmd", "bat", "com"] {
            let cand = dir.join(format!("{program}.{ext}"));
            if cand.is_file() {
                return Ok(cand.to_string_lossy().into_owned());
            }
        }
        // The token may already carry an extension (e.g. `code.cmd`).
        let bare = dir.join(program);
        if bare.is_file() {
            return Ok(bare.to_string_lossy().into_owned());
        }
    }
    Err(format!(
        "'{program}' was not found on PATH — install it, or set the full \
         program path in Settings → General → External tools"
    ))
}

/// Fire-and-forget spawn for a tool launch. CREATE_NO_WINDOW
/// applies to ALL tool spawns: it kills the console flash that
/// `cmd`-builtin templates (`cmd /C copy …`) would produce, and GUI tools
/// ignore the flag. std wraps `.cmd`/`.bat` natively — never wrap
/// manually (a manual `cmd /C` wrap breaks spaced program
/// paths via cmd's strip-first-and-last-quote rule). When the tool is cmd
/// itself, std would quote its arguments for any other program, so the plan
/// brings the command line along.
#[cfg(windows)]
fn spawn_tool(program: &str, plan: &ops::LaunchPlan) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(program);
    match &plan.cmd {
        Some(own) => cmd.raw_arg(&own.line).envs(own.variables.iter().map(|(name, file)| (name, file))),
        None => cmd.args(&plan.args),
    };
    cmd.creation_flags(CREATE_NO_WINDOW).spawn().map(|_| ())
}

#[cfg(not(windows))]
fn spawn_tool(program: &str, plan: &ops::LaunchPlan) -> std::io::Result<()> {
    std::process::Command::new(program).args(&plan.args).spawn().map(|_| ())
}

fn launch_tool(plan: &ops::LaunchPlan) -> Result<(), String> {
    let program = resolve_tool_program(&plan.program)?;
    spawn_tool(&program, plan).map_err(|e| format!("failed to launch {program}: {e}"))
}

impl Core {
    /// The external editor in effect right now: the user's override when set,
    /// else VS Code's `code` when on PATH. `None` = nothing usable — the ⋯ menu
    /// disables the editor item and points at Settings → General.
    pub fn resolve_editor(&self) -> Result<Option<String>, String> {
        let s = self.settings().lock().map_err(|e| e.to_string())?;
        match s.ui.external_editor.as_deref() {
            Some(p) if !p.trim().is_empty() => Ok(Some(p.to_string())),
            _ if gud_terminal::on_path("code") => Ok(Some("code".to_string())),
            _ => Ok(None),
        }
    }

    /// Launch an external program for a repo: `editor`, `terminal` or
    /// `explorer`. Fire-and-forget — the spawned program owns its window; we
    /// only report whether the spawn itself failed. `editor_profile`
    /// names a saved named-editor profile for the `editor` target; its program
    /// replaces the default resolution.
    pub fn open_externally(
        &self,
        path: String,
        what: ExternalTarget,
        editor_profile: Option<String>,
    ) -> Result<(), String> {
        let repo = PathBuf::from(&path);
        if !repo.is_dir() {
            return Err(format!("not a directory: {path}"));
        }
        let (shell_override, editor_override) = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            (s.ui.terminal_shell.clone(), s.ui.external_editor.clone())
        };
        match what {
            ExternalTarget::Editor => {
                let named = editor_profile.as_deref().map(str::trim).filter(|n| !n.is_empty());
                let editor = match named {
                    Some(name) => {
                        let s = self.settings().lock().map_err(|e| e.to_string())?;
                        s.ui.editor_profiles
                            .iter()
                            .find(|p| p.name == name)
                            .map(|p| p.program.clone())
                            .ok_or_else(|| {
                                format!(
                                    "named editor '{name}' not found — edit the \
                                     profiles in Settings → General"
                                )
                            })?
                    }
                    None => editor_override
                        .filter(|p| !p.trim().is_empty())
                        .or_else(|| gud_terminal::on_path("code").then(|| "code".to_string()))
                        .ok_or_else(|| {
                            "No external editor found: set one in Settings → General \
                             (or install VS Code)."
                                .to_string()
                        })?,
                };
                spawn_external_editor(&editor, &repo)
            }
            ExternalTarget::Terminal => {
                // Override → Windows Terminal → Command Prompt.
                #[cfg(windows)]
                let shell = shell_override
                    .filter(|p| !p.trim().is_empty())
                    .or_else(|| gud_terminal::on_path("wt.exe").then(|| "wt.exe".to_string()))
                    .unwrap_or_else(|| "cmd.exe".to_string());
                #[cfg(not(windows))]
                let shell = shell_override
                    .filter(|p| !p.trim().is_empty())
                    .unwrap_or_else(|| std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string()));
                spawn_external_terminal(&shell, &repo)
            }
            ExternalTarget::Explorer => {
                gud_terminal::open_folder(&repo).map_err(|e| format!("cannot open the folder: {e}"))
            }
        }
    }

    /// Launch the configured merge tool for one conflicted file.
    /// Resolution order: settings override (Settings → General → External
    /// tools) → `merge.guitool` → `merge.tool` → actionable Err. Fire-and-
    /// forget (documented deviation from `git mergetool`: no exit-code trust,
    /// no backups — the tool owns the worktree file); the conflicts panel
    /// refreshes when the file changes (watcher + window focus). Returns the
    /// tool label for the launch toast.
    pub async fn open_in_merge_tool(&self, path: String, file: String) -> Result<String, String> {
        let override_tool = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            s.ui.tools.merge_tool.clone().filter(|t| !t.trim().is_empty())
        };
        let plan = ops::merge_tool_launch(
            self.executor(),
            std::path::Path::new(&path),
            override_tool.as_deref(),
            &file,
        )
        .await
        .map_err(|e| e.to_string())?;
        launch_tool(&plan)?;
        Ok(plan.label)
    }

    /// Open one file from a repo in the external editor. Same
    /// resolution as the ⋯ menu's editor target (settings override → `code` on
    /// PATH). Returns the editor label for the launch toast.
    pub fn open_file_in_editor(&self, path: String, file: String) -> Result<String, String> {
        let editor_override = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            s.ui.external_editor.clone()
        };
        let editor = editor_override
            .filter(|p| !p.trim().is_empty())
            .or_else(|| gud_terminal::on_path("code").then(|| "code".to_string()))
            .ok_or_else(|| {
                "No external editor found: set one in Settings → General \
                 (or install VS Code)."
                    .to_string()
            })?;
        let abs = PathBuf::from(&path).join(&file);
        if !abs.is_file() {
            return Err(format!("file not found: {file}"));
        }
        spawn_external_editor(&editor, &abs)?;
        Ok(editor)
    }

    /// Open one file's diff in the configured diff tool. `staged` picks the comparison shape: a
    /// staged-only file compares HEAD vs index (`git difftool --cached` shape),
    /// anything with worktree changes compares worktree vs index (plain
    /// `git difftool` shape). Resolution + spawn mirror `open_in_merge_tool`.
    pub async fn open_in_diff_tool(
        &self,
        path: String,
        file: String,
        staged: bool,
    ) -> Result<String, String> {
        let override_tool = {
            let s = self.settings().lock().map_err(|e| e.to_string())?;
            s.ui.tools.diff_tool.clone().filter(|t| !t.trim().is_empty())
        };
        let mode = if staged { ops::DiffMode::HeadVsIndex } else { ops::DiffMode::WorktreeVsIndex };
        let plan = ops::diff_tool_launch(
            self.executor(),
            std::path::Path::new(&path),
            override_tool.as_deref(),
            &file,
            mode,
        )
        .await
        .map_err(|e| e.to_string())?;
        launch_tool(&plan)?;
        Ok(plan.label)
    }
}

#[cfg(all(test, windows))]
mod tool_tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::*;

    /// Let the template write what is staged over the file, and return the
    /// files that are there afterwards.
    async fn restore(template: &str, name: &str) -> Result<Vec<String>, String> {
        let dir = tempfile::tempdir().unwrap();
        let (repo, file) = (dir.path(), dir.path().join(name));
        let git = gud_git::GitExecutor::system();
        git.run_ok(repo, &["init", "-q"]).await.unwrap();
        git.run_ok(repo, &["config", "core.autocrlf", "false"]).await.unwrap();
        git.run_ok(repo, &["config", "difftool.restore.cmd", template]).await.unwrap();
        std::fs::write(&file, "staged").unwrap();
        git.run_ok(repo, &["add", "."]).await.unwrap();
        std::fs::write(&file, "changed").unwrap();
        let mode = ops::DiffMode::WorktreeVsIndex;
        let plan = ops::diff_tool_launch(&git, repo, Some("restore"), name, mode).await.unwrap();
        launch_tool(&plan)?;
        let start = Instant::now();
        // It cannot be read while cmd still writes it.
        while std::fs::read(&file).ok().as_deref() != Some(b"staged") {
            if start.elapsed() > Duration::from_secs(3) {
                return Err(format!("not restored, but there is {:?}", files(repo)));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(files(repo))
    }

    fn files(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).unwrap();
        entries.map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n != ".git").collect()
    }

    #[tokio::test]
    async fn a_file_name_is_never_a_command_for_cmd() {
        let mut wrong = Vec::new();
        for template in [
            r#"cmd /C copy /y "$REMOTE" "$LOCAL""#,
            r#"cmd /C copy /y $REMOTE $LOCAL"#,
            r#"cmd.exe /d /c "copy /y $REMOTE $LOCAL""#,
            r#"cmd /c 'copy /y "$REMOTE" "$LOCAL"'"#,
            r#"cmd /c type $REMOTE >$LOCAL && echo done"#,
        ] {
            // Never try %CMDCMDLINE% here: when this fails, cmd starts itself
            // again without end.
            for name in ["plain.txt", "with blank.txt", "a&b.txt", "a b&c.txt", "%OS%^(1)&b.txt"] {
                let result = restore(template, name).await;
                if result != Ok(vec![name.to_string()]) {
                    wrong.push(format!("{template} with {name}: {result:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_hears_what_no_browser_would_get() {
        for refused in ["javascript:alert(1)", "file:///c:/windows", "calc.exe"] {
            assert!(open_in_browser(refused.into()).is_err(), "{refused}");
        }
    }
}
