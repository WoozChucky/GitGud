//! `gud` — GitGud CLI.
//!
//! Opens repos in the running GitGud app via the socket service `cli`
//! domain, prints status locally (works with no app running), renders the
//! commit graph in the terminal, and reports system configuration.

mod args;
mod completion;
mod render;

use std::path::{Path, PathBuf};

use gud_git::ops;
use gud_integrations::{
    Discussion, GitHubAdapter, HostingAdapter, IssueQuery, IssueState, IssueTrackerAdapter, MergeMethod,
    MergeOutcome, PrState,
};
use gud_ipc::{SocketClient, DOMAIN_CLI};
use gud_store::{Login, Settings};

#[tokio::main]
async fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match args::parse_args(&argv) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("gud: {e}\n");
            args::print_help();
            std::process::exit(2);
        }
    };
    std::process::exit(run(parsed).await);
}

/// The settings of the active profile. Ends `gud` when they are there but
/// cannot be read: nothing is known without them, and a change would replace
/// them.
fn load_settings() -> Settings {
    Settings::load().unwrap_or_else(|e| {
        eprintln!("gud: {e}");
        std::process::exit(1)
    })
}

/// Changes settings and the secret that goes with them: both or neither.
fn change_login<P: Clone>(
    settings: &mut Settings,
    login: Login,
    secret: Option<&str>,
    part: fn(&mut Settings) -> &mut P,
    change: impl FnOnce(&mut P),
) -> Result<(), String> {
    let save = |settings: &mut Settings, change: &mut dyn FnMut(&mut Settings)| {
        settings.change(change).map(drop).map_err(|e| e.to_string())
    };
    settings.change_login(login, secret, part, change, save).map_err(|e| e.to_string())
}

/// Whether there is a token. Not for using it: that takes the server it is for,
/// which [`Settings::secret`] sees to.
fn is_connected(settings: &Settings, key: &str) -> bool {
    settings.vault().token(key).is_some()
}

async fn run(parsed: args::ParsedArgs) -> i32 {
    // `github`/`gitlab`/`bitbucket`/`azure` subcommands are account-level: no
    // repo needed, so they run
    // before repo resolution. `completion` likewise.
    if parsed.command == args::Command::Github {
        return cmd_hosting(&parsed, HostProvider::Github).await;
    }
    if parsed.command == args::Command::Gitlab {
        return cmd_hosting(&parsed, HostProvider::Gitlab).await;
    }
    if parsed.command == args::Command::Bitbucket {
        return cmd_hosting(&parsed, HostProvider::Bitbucket).await;
    }
    if parsed.command == args::Command::Azure {
        return cmd_hosting(&parsed, HostProvider::Azure).await;
    }
    if parsed.command == args::Command::Codeberg {
        return cmd_hosting(&parsed, HostProvider::Codeberg).await;
    }
    // `jira` is account-level AND repo-free: the issue
    // tracker connects independently of any repo, so it runs here
    // before repo resolution like the hosting commands.
    if parsed.command == args::Command::Jira {
        return cmd_jira(&parsed).await;
    }
    // `trello` is account-level AND repo-free like jira.
    if parsed.command == args::Command::Trello {
        return cmd_trello(&parsed).await;
    }
    if parsed.command == args::Command::Completion {
        return completion::cmd_completion(&parsed);
    }
    let target = match &parsed.target {
        Some(t) => PathBuf::from(t),
        None => match std::env::current_dir() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("gud: cannot read current dir: {e}");
                return 1;
            }
        },
    };
    let repo = match find_repo(&target) {
        Some(r) => r,
        None => {
            eprintln!("gud: no git repository found at {}", target.display());
            return 1;
        }
    };
    match parsed.command {
        args::Command::Open => open_in_app(&repo, parsed.hidden, parsed.json).await,
        args::Command::Status => print_status(&repo, parsed.json).await,
        args::Command::Graph => cmd_graph(&repo, &parsed).await,
        args::Command::Setup => cmd_setup(&parsed).await,
        args::Command::Version => {
            println!("gud {}", env!("CARGO_PKG_VERSION"));
            0
        }
        args::Command::Pr => cmd_pr(&repo, &parsed).await,
        args::Command::Issue => cmd_issue(&repo, &parsed).await,
        args::Command::Github => 0,     // handled before repo resolution
        args::Command::Gitlab => 0,     // handled before repo resolution
        args::Command::Bitbucket => 0,  // handled before repo resolution
        args::Command::Azure => 0,      // handled before repo resolution
        args::Command::Codeberg => 0,   // handled before repo resolution
        args::Command::Jira => 0,       // handled before repo resolution
        args::Command::Trello => 0,     // handled before repo resolution
        args::Command::Completion => 0, // handled before repo resolution
    }
}

/// Default `graph` row cap; `-n 0` overrides to "all".
const DEFAULT_GRAPH_LIMIT: usize = 100;

async fn cmd_graph(repo: &Path, parsed: &args::ParsedArgs) -> i32 {
    // `gud graph --gitgud`: hand off to the desktop app.
    if parsed.open_in_app {
        return open_in_app(repo, parsed.hidden, parsed.json).await;
    }
    let exec = gud_git::GitExecutor::system();
    let limit = match parsed.limit {
        None => Some(DEFAULT_GRAPH_LIMIT),
        Some(0) => None,
        Some(n) => Some(n),
    };
    let feed = match ops::graph::graph(&exec, repo, limit, &[]).await {
        Ok(f) => f,
        Err(e) => {
            eprintln!("gud: {e}");
            return 1;
        }
    };
    if parsed.json {
        match serde_json::to_string(&feed) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("gud: {e}");
                return 1;
            }
        }
        return 0;
    }
    if feed.rows.is_empty() {
        println!("(no commits)");
        return 0;
    }
    let color = std::io::IsTerminal::is_terminal(&std::io::stdout())
        && !parsed.no_color
        && std::env::var_os("NO_COLOR").is_none();
    for line in render::graph_lines(&feed, &render::RenderOpts { color }) {
        println!("{line}");
    }
    0
}

/// `gud setup`: local system configuration (no platform account).
async fn cmd_setup(parsed: &args::ParsedArgs) -> i32 {
    let exec = gud_git::GitExecutor::system();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let git_version = exec
        .run_ok(&cwd, &["--version"])
        .await
        .map(|r| r.stdout.trim().to_string())
        .unwrap_or_else(|_| "(git not found)".to_string());
    let helper_checks: Vec<(&str, bool)> = ["gud-askpass", "gud-seqeditor", "gud-editor"]
        .iter()
        .map(|name| {
            let ok = std::env::current_exe().ok().and_then(|exe| {
                exe.parent()
                    .map(|dir| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
                    .map(|p| p.is_file())
            });
            (*name, ok.unwrap_or(false))
        })
        .collect();
    let helpers = helper_checks
        .iter()
        .map(|(k, v)| ((*k).to_string(), serde_json::json!(v)))
        .collect::<serde_json::Map<_, _>>();
    let info = serde_json::json!({
        "git_version": git_version,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "app_version": env!("CARGO_PKG_VERSION"),
        "helpers": helpers,
        "app_running": gud_ipc::portfile::read().is_some(),
        "settings_path": Settings::path().display().to_string(),
        "default_shell": gud_terminal::default_shell(),
        "shells": gud_terminal::shell_candidates(),
    });
    if parsed.json {
        println!("{info}");
        return 0;
    }
    println!("git:        {git_version}");
    println!("platform:   {} {}", std::env::consts::OS, std::env::consts::ARCH);
    println!("app:        GitGud CLI {}", env!("CARGO_PKG_VERSION"));
    let hs: Vec<String> =
        helper_checks.iter().map(|(k, v)| format!("{k} {}", if *v { "ok" } else { "MISSING" })).collect();
    println!("helpers:    {}", hs.join(", "));
    match gud_ipc::portfile::read() {
        Some(port) => println!("app state:  running (ipc port {port})"),
        None => println!("app state:  not running"),
    }
    println!("settings:   {}", info["settings_path"].as_str().unwrap_or("?"));
    if let Some(def) = info["default_shell"].as_str() {
        println!("shell:      {def} (auto)");
    }
    if let Some(shells) = info["shells"].as_array() {
        let list: Vec<String> = shells
            .iter()
            .filter_map(|s| {
                let label = s.get("label")?.as_str()?;
                let prog = s.get("program")?.as_str()?;
                let ok = s.get("on_path").and_then(|v| v.as_bool()).unwrap_or(false);
                Some(format!("{label} ({prog}){}", if ok { "" } else { " [not on PATH]" }))
            })
            .collect();
        if !list.is_empty() {
            println!("shells:     {}", list.join(", "));
        }
    }
    0
}

// ---- Hosting platform commands (Phase 5 parts 5d + 5l) ----
//
// Same stack as the app's Pull requests tab: origin remote →
// hosting resolution → PAT from the OS credential store → adapter. The
// keyring entry is shared with Settings → Integrations, so connecting in
// either place enables both. Part 5l: GitLab joins GitHub — `pr`/`issue`
// dispatch on the origin's provider, and `gud gitlab` mirrors `gud github`.
// Part 5n: `resolve_hosting` also matches configured
// self-hosted server roots (GitHub Enterprise / self-hosted GitLab).

/// Which hosting provider an account-level command targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostProvider {
    Github,
    Gitlab,
    Bitbucket,
    Azure,
    Codeberg,
}

impl HostProvider {
    /// Keyring target name (`integration_*` API is provider-generic).
    fn key(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Bitbucket => "bitbucket",
            Self::Azure => "azure-devops",
            Self::Codeberg => "codeberg",
        }
    }

    /// Display name for user-facing strings (English, per error-string policy).
    fn display(self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitlab => "GitLab",
            Self::Bitbucket => "Bitbucket",
            Self::Azure => "Azure DevOps",
            Self::Codeberg => "Codeberg",
        }
    }

    /// The CLI subcommand word (`gud <cmd> …`). Differs from `key()`
    /// only for Azure: the subcommand is `azure` while the keyring
    /// target is `azure-devops`.
    fn cmd(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Bitbucket => "bitbucket",
            Self::Azure => "azure",
            Self::Codeberg => "codeberg",
        }
    }

    /// Whether `login` (the browser sign-in) exists.
    fn has_login(self) -> bool {
        matches!(self, Self::Github | Self::Gitlab)
    }

    /// What `connect` takes, for usage hints.
    fn token_word(self) -> &'static str {
        match self {
            Self::Bitbucket => "token",
            Self::Azure => "pat",
            _ => "token",
        }
    }

    /// The shared provider enum (OAuth flow is provider-keyed).
    fn provider(self) -> gud_integrations::Provider {
        match self {
            Self::Github => gud_integrations::Provider::GitHub,
            Self::Gitlab => gud_integrations::Provider::GitLab,
            Self::Bitbucket => gud_integrations::Provider::Bitbucket,
            Self::Azure => gud_integrations::Provider::AzureDevOps,
            Self::Codeberg => gud_integrations::Provider::Codeberg,
        }
    }

    /// Configured self-hosted server root, if any. Bitbucket
    /// and Azure DevOps are cloud-only — there is no server root setting for them, so
    /// always `None`.
    fn server_root(self, settings: &Settings) -> Option<String> {
        match self {
            Self::Github => settings.hosting.github_base_url.clone(),
            Self::Gitlab => settings.hosting.gitlab_base_url.clone(),
            Self::Bitbucket => None,
            Self::Azure => None,
            Self::Codeberg => None,
        }
    }
}

/// Adapter for account-level `connect`: uses the configured
/// self-hosted server root when set (API base derived via `api_base`),
/// the cloud default otherwise. `login` does NOT use this — OAuth
/// sign-in targets the cloud providers (custom-server OAuth is out of
/// scope).
fn connect_adapter(
    settings: &Settings,
    provider: HostProvider,
    token: &str,
    organization: Option<&str>,
) -> Result<Box<dyn HostingAdapter>, String> {
    let p = provider.provider();
    let api_base = match provider.server_root(settings).as_deref() {
        Some(root) => Some(gud_integrations::api_base(p, root).map_err(|e| e.to_string())?),
        None => None,
    };
    let adapter: Box<dyn HostingAdapter> = match p {
        gud_integrations::Provider::GitHub => match api_base {
            Some(base) => Box::new(GitHubAdapter::with_base_url(base, token).map_err(|e| e.to_string())?),
            None => Box::new(GitHubAdapter::new(token).map_err(|e| e.to_string())?),
        },
        gud_integrations::Provider::GitLab => match api_base {
            Some(base) => Box::new(
                gud_integrations::GitLabAdapter::with_base_url(base, token).map_err(|e| e.to_string())?,
            ),
            None => Box::new(gud_integrations::GitLabAdapter::new(token).map_err(|e| e.to_string())?),
        },
        // Cloud-only: `server_root()` is always None
        // for Bitbucket/Azure DevOps, so the base arms are defensive-only.
        gud_integrations::Provider::Bitbucket => {
            Box::new(gud_integrations::BitbucketAdapter::new(token).map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::AzureDevOps => {
            let adapter = gud_integrations::AzureDevOpsAdapter::new(token)
                .and_then(|adapter| adapter.for_organization(organization.unwrap_or_default()));
            Box::new(adapter.map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::Codeberg => {
            Box::new(gud_integrations::CodebergAdapter::new(token).map_err(|e| e.to_string())?)
        }
    };
    Ok(adapter)
}

/// Origin + stored token → live adapter (fresh per call, app pattern).
/// Provider + repo come from [`gud_integrations::resolve_hosting`]: cloud
/// hosts first, then configured self-hosted server roots (a
/// match derives the API base for `with_base_url`). The token is the one
/// stored for that provider. `Box<dyn HostingAdapter>` keeps
/// `cmd_pr`/`cmd_issue` provider-agnostic.
async fn hosting_adapter(
    repo: &Path,
) -> Result<(Box<dyn HostingAdapter>, gud_integrations::RepoRef), String> {
    let exec = gud_git::GitExecutor::system();
    let remotes = ops::branch::remotes(&exec, repo).await.map_err(|e| e.to_string())?;
    let origin = remotes.iter().find(|r| r.name == "origin").map(|r| r.url.as_str()).unwrap_or("");
    let settings = load_settings();
    let resolved = gud_integrations::resolve_hosting(
        origin,
        settings.hosting.github_base_url.as_deref(),
        settings.hosting.gitlab_base_url.as_deref(),
    )
    .ok_or_else(|| {
        "no GitHub/GitLab/Bitbucket/Azure DevOps/Codeberg origin remote — pr/issue commands need a github.com, gitlab.com, bitbucket.org, dev.azure.com or codeberg.org origin, or a configured self-hosted server (Settings → Integrations, or `gud github connect <token> --server-url <url>`)".to_string()
    })?;
    let key = match resolved.provider {
        gud_integrations::Provider::GitHub => "github",
        gud_integrations::Provider::GitLab => "gitlab",
        gud_integrations::Provider::Bitbucket => "bitbucket",
        gud_integrations::Provider::AzureDevOps => "azure-devops",
        gud_integrations::Provider::Codeberg => "codeberg",
    };
    let display = match resolved.provider {
        gud_integrations::Provider::GitHub => "GitHub",
        gud_integrations::Provider::GitLab => "GitLab",
        gud_integrations::Provider::Bitbucket => "Bitbucket",
        gud_integrations::Provider::AzureDevOps => "Azure DevOps",
        gud_integrations::Provider::Codeberg => "Codeberg",
    };
    // Hints name the CLI subcommand (`azure`, not the keyring target
    // `azure-devops`).
    let cmd = match resolved.provider {
        gud_integrations::Provider::GitHub => "github",
        gud_integrations::Provider::GitLab => "gitlab",
        gud_integrations::Provider::Bitbucket => "bitbucket",
        gud_integrations::Provider::AzureDevOps => "azure",
        gud_integrations::Provider::Codeberg => "codeberg",
    };
    // The token of one's own server is for that one only.
    let own = match resolved.provider {
        gud_integrations::Provider::GitHub => &settings.hosting.github_base_url,
        gud_integrations::Provider::GitLab => &settings.hosting.gitlab_base_url,
        _ => &None,
    };
    let token = match own.is_some() == resolved.api_base.is_some() {
        true => settings.secret(Login::Integration(key)).map_err(|e| e.to_string())?,
        false => None,
    };
    let token = token.ok_or_else(|| {
        format!("{display} is not connected — run `gud {cmd} connect <token>` (or Settings → Integrations in the app)")
    })?;
    let adapter: Box<dyn HostingAdapter> = match resolved.provider {
        gud_integrations::Provider::GitHub => {
            let a = match resolved.api_base {
                Some(base) => GitHubAdapter::with_base_url(base, &token),
                None => GitHubAdapter::new(&token),
            };
            Box::new(a.map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::GitLab => {
            let a = match resolved.api_base {
                Some(base) => gud_integrations::GitLabAdapter::with_base_url(base, &token),
                None => gud_integrations::GitLabAdapter::new(&token),
            };
            Box::new(a.map_err(|e| e.to_string())?)
        }
        // Cloud-only: `resolve_hosting` never sets an
        // API base for bitbucket.org / dev.azure.com origins.
        gud_integrations::Provider::Bitbucket => {
            Box::new(gud_integrations::BitbucketAdapter::new(&token).map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::AzureDevOps => {
            Box::new(gud_integrations::AzureDevOpsAdapter::new(&token).map_err(|e| e.to_string())?)
        }
        gud_integrations::Provider::Codeberg => {
            Box::new(gud_integrations::CodebergAdapter::new(&token).map_err(|e| e.to_string())?)
        }
    };
    Ok((adapter, resolved.repo))
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Default list cap for `pr list`/`issue list`; `-n 0` → the adapter's
/// single-page ceiling.
fn list_limit(parsed: &args::ParsedArgs) -> usize {
    match parsed.limit {
        None => 50,
        Some(0) => 100,
        Some(n) => n.min(100),
    }
}

async fn cmd_pr(repo: &Path, parsed: &args::ParsedArgs) -> i32 {
    let (adapter, repo_ref) = match hosting_adapter(repo).await {
        Ok(x) => x,
        Err(e) => {
            eprintln!("gud: {e}");
            return 1;
        }
    };
    match parsed.sub.as_deref().unwrap_or("list") {
        "list" => {
            let st = match parsed.state.as_deref() {
                Some("merged") => PrState::Merged,
                Some("closed") => PrState::Closed,
                _ => PrState::Open,
            };
            let prs = match adapter.list_prs(&repo_ref, st, list_limit(parsed)).await {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&prs);
            }
            if prs.is_empty() {
                println!("(no {} pull requests)", parsed.state.as_deref().unwrap_or("open"));
                return 0;
            }
            let now = now_secs();
            for p in &prs {
                println!("{}", render::pr_line(p, now));
            }
            0
        }
        "view" => {
            let number = parsed.number.unwrap_or(0);
            let pr = match adapter.get_pr(&repo_ref, number).await {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let Discussion { comments, has_more } = match adapter.list_comments(&repo_ref, number).await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&serde_json::json!({ "pr": pr, "comments": comments }));
            }
            let now = now_secs();
            let state = match pr.state {
                PrState::Open => {
                    if pr.draft {
                        "draft"
                    } else {
                        "open"
                    }
                }
                PrState::Merged => "merged",
                PrState::Closed => "closed",
            };
            println!("#{}  {}", pr.number, pr.title);
            println!("    {} → {} · by {} · {}", pr.source_branch, pr.target_branch, pr.author.login, state);
            println!("    updated {}", render::iso_age(&pr.updated_at, now));
            println!("    {}", pr.url);
            println!();
            if comments.is_empty() {
                println!("  (no comments)");
            } else {
                if has_more {
                    println!("  (only the newest {} comments)\n", comments.len());
                }
                for c in &comments {
                    println!("  {} · {}", c.author.login, render::iso_age(&c.created_at, now));
                    for line in c.body.lines() {
                        println!("    {line}");
                    }
                    println!();
                }
            }
            0
        }
        "comment" => {
            let number = parsed.number.unwrap_or(0);
            let comment =
                match adapter.add_comment(&repo_ref, number, parsed.message.as_deref().unwrap_or("")).await {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("gud: {e}");
                        return 1;
                    }
                };
            if parsed.json {
                return emit_json(&comment);
            }
            println!("comment added to #{}", number);
            0
        }
        _ => {
            // "merge" (validated in args.rs)
            let number = parsed.number.unwrap_or(0);
            let method = match parsed.method.as_deref() {
                Some("squash") => MergeMethod::Squash,
                Some("rebase") => MergeMethod::Rebase,
                _ => MergeMethod::Merge,
            };
            let done = match adapter.merge_pr(&repo_ref, number, method, None).await {
                Ok(MergeOutcome::Merged) => "merged",
                Ok(MergeOutcome::Queued) => "queued",
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&serde_json::json!({ done: number, "method": method.wire() }));
            }
            println!("{done} #{number} via {}", method.wire());
            0
        }
    }
}

async fn cmd_issue(repo: &Path, parsed: &args::ParsedArgs) -> i32 {
    let (adapter, repo_ref) = match hosting_adapter(repo).await {
        Ok(x) => x,
        Err(e) => {
            eprintln!("gud: {e}");
            return 1;
        }
    };
    let st = if parsed.state.as_deref() == Some("closed") { IssueState::Closed } else { IssueState::Open };
    let issues = match adapter.list_issues(&repo_ref, st, list_limit(parsed)).await {
        Ok(i) => i,
        Err(e) => {
            eprintln!("gud: {e}");
            return 1;
        }
    };
    if parsed.json {
        return emit_json(&issues);
    }
    if issues.is_empty() {
        println!("(no {} issues)", parsed.state.as_deref().unwrap_or("open"));
        return 0;
    }
    let now = now_secs();
    for i in &issues {
        println!("{}", render::issue_line(i, now));
    }
    0
}

/// `gud github …` / `gud gitlab …`: one code path,
/// provider parameter. Account-level: no repo resolution, no target
/// beyond the connect token.
async fn cmd_hosting(parsed: &args::ParsedArgs, provider: HostProvider) -> i32 {
    let key = provider.key();
    // Hints name the CLI subcommand, which differs from the keyring
    // target for Azure (`azure` vs `azure-devops`).
    let cmd = provider.cmd();
    // Once for all: another profile can be active by the time a server has
    // answered, and this belongs to the one it was asked for.
    let mut settings = load_settings();
    match parsed.sub.as_deref().unwrap_or("status") {
        "status" => {
            // Local-only (mirrors the app's integrations_status): no
            // network, instant. `server`: the configured
            // self-hosted root, `null` when cloud-only.
            let connected = is_connected(&settings, key);
            let server = provider.server_root(&settings);
            if parsed.json {
                return emit_json(&serde_json::json!({ "connected": connected, "server": server }));
            }
            if let Some(url) = &server {
                println!("{key}:   server: {url} (self-hosted)");
            }
            if connected {
                println!("{key}:   connected (token in the OS credential store)");
            } else if !provider.has_login() {
                // No `login` sub (OAuth deferred).
                println!("{key}:   not connected");
                let org = if provider == HostProvider::Azure { " --org <organization>" } else { "" };
                println!("          run `gud {cmd} connect <{}>{org}`", provider.token_word());
                println!("          (or Settings → Integrations in the app)");
            } else {
                println!("{key}:   not connected");
                println!("          run `gud {cmd} connect <token>` or `gud {cmd} login`");
                println!("          (or Settings → Integrations in the app)");
            }
            0
        }
        "connect" => {
            // `--server-url`: normalize + persist BEFORE the
            // network round-trip, so a bad URL fails fast and the
            // validation below hits the configured server.
            if let Some(url) = parsed.server_url.clone() {
                match gud_integrations::normalize_server_root(&url) {
                    Ok(Some(normalized)) => {
                        let part: fn(&mut Settings) -> &mut Option<String> = match provider {
                            HostProvider::Gitlab => |s| &mut s.hosting.gitlab_base_url,
                            // args.rs rejects `--server-url` for the others.
                            _ => |s| &mut s.hosting.github_base_url,
                        };
                        let known = provider.server_root(&settings);
                        // The stored token is for the server before.
                        let saved = if known
                            .is_some_and(|known| gud_integrations::is_same_address(&known, &normalized))
                        {
                            Ok(())
                        } else {
                            let login = Login::Integration(key);
                            change_login(&mut settings, login, None, part, |url| *url = Some(normalized))
                        };
                        if let Err(e) = saved {
                            eprintln!("gud: cannot save the server URL: {e}");
                            return 1;
                        }
                    }
                    Ok(None) => {
                        eprintln!("gud: empty --server-url");
                        return 1;
                    }
                    Err(e) => {
                        eprintln!("gud: {e}");
                        return 1;
                    }
                }
            }
            // `-` reads the first stdin line: keeps the token out of shell
            // history and process listings.
            let token = match parsed.target.as_deref() {
                Some("-") => {
                    let mut line = String::new();
                    if let Err(e) = std::io::stdin().read_line(&mut line) {
                        eprintln!("gud: cannot read stdin: {e}");
                        return 1;
                    }
                    line.trim().to_string()
                }
                Some(t) => t.to_string(),
                None => {
                    eprintln!("gud: usage: gud {cmd} connect <token|->");
                    return 2;
                }
            };
            if token.is_empty() {
                eprintln!("gud: empty token");
                return 1;
            }
            // Validate against the real API BEFORE storing (app contract): the
            // UI/CLI never keeps a dead token. With a
            // self-hosted server configured, validation hits
            // that server.
            let adapter = match connect_adapter(&settings, provider, &token, parsed.org.as_deref()) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let login = match adapter.whoami().await {
                Ok(u) => u.login,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let stored = match (provider, &parsed.org) {
                // The app lists the organization's repositories with it.
                (HostProvider::Azure, Some(organization)) => change_login(
                    &mut settings,
                    Login::Integration(key),
                    Some(&token),
                    |s| &mut s.hosting.azure_organization,
                    |stored| *stored = Some(organization.clone()),
                ),
                // Refused when the server was changed meanwhile.
                _ => settings.set_secret(Login::Integration(key), Some(&token)).map_err(|e| e.to_string()),
            };
            if let Err(e) = stored {
                eprintln!("gud: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "login": login }));
            }
            println!("connected to {} as {login}", provider.display());
            0
        }
        "login" => {
            // OAuth PKCE browser sign-in. Client ID: the flag
            // wins and is persisted to settings for next time; otherwise
            // the stored value is used. Same validate-then-store contract
            // as `connect`: whoami before the keyring write.
            // Custom-server OAuth is out of scope: sign-in
            // always targets the cloud provider.
            // Bitbucket/Azure DevOps OAuth is deferred — args.rs rejects
            // `bitbucket login`/`azure login`, so this is a defensive
            // guard; the Provider matches below carry the same shape.
            if !provider.has_login() {
                eprintln!(
                    "gud: {} sign-in is not wired up yet — use {} (`gud {} connect <{}>`)",
                    provider.display(),
                    if provider == HostProvider::Bitbucket { "an API token" } else { "an access token" },
                    cmd,
                    provider.token_word()
                );
                return 1;
            }
            if let Some(url) = provider.server_root(&settings) {
                eprintln!(
                    "gud: the browser signs in at the cloud provider, and its token is not for the configured server {url} — use `gud {cmd} connect <token|->`"
                );
                return 1;
            }
            let client_id = match parsed.client_id.clone() {
                Some(id) => {
                    let id = id.trim().to_string();
                    if id.is_empty() {
                        eprintln!("gud: empty --client-id");
                        return 1;
                    }
                    let saved = settings.change(|settings| match provider {
                        HostProvider::Github => settings.oauth.github_client_id = Some(id.clone()),
                        HostProvider::Gitlab => settings.oauth.gitlab_client_id = Some(id.clone()),
                        // Defensive: the login branch guards Bitbucket/Azure above.
                        HostProvider::Bitbucket | HostProvider::Azure | HostProvider::Codeberg => {}
                    });
                    if let Err(e) = saved {
                        eprintln!("gud: cannot save the client ID: {e}");
                        return 1;
                    }
                    id
                }
                None => {
                    let stored = match provider {
                        HostProvider::Github => settings.oauth.github_client_id.clone(),
                        HostProvider::Gitlab => settings.oauth.gitlab_client_id.clone(),
                        // Defensive: the login branch guards Bitbucket/Azure above.
                        HostProvider::Bitbucket | HostProvider::Azure | HostProvider::Codeberg => None,
                    };
                    match stored {
                        Some(id) => id,
                        None => {
                            eprintln!("gud: no OAuth client ID configured for {}", provider.display());
                            eprintln!(
                                "     register an OAuth app with redirect URI {} first{}, then run:",
                                gud_integrations::oauth::redirect_uri(),
                                if provider == HostProvider::Github {
                                    " and tick \"Enable Device Flow\""
                                } else {
                                    ""
                                }
                            );
                            eprintln!("     `gud {cmd} login --client-id <id>`");
                            return 2;
                        }
                    }
                }
            };
            let token = match browser_sign_in(provider, &client_id).await {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let adapter: Box<dyn HostingAdapter> = match provider {
                HostProvider::Github => match GitHubAdapter::new(&token.access_token) {
                    Ok(a) => Box::new(a),
                    Err(e) => {
                        eprintln!("gud: {e}");
                        return 1;
                    }
                },
                HostProvider::Gitlab => match gud_integrations::GitLabAdapter::new(&token.access_token) {
                    Ok(a) => Box::new(a),
                    Err(e) => {
                        eprintln!("gud: {e}");
                        return 1;
                    }
                },
                // Defensive: the login branch guards Bitbucket/Azure above.
                HostProvider::Bitbucket | HostProvider::Azure | HostProvider::Codeberg => {
                    eprintln!("gud: {} sign-in is not wired up yet", provider.display());
                    return 1;
                }
            };
            let login = match adapter.whoami().await {
                Ok(u) => u.login,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if let Err(e) = settings.set_secret(Login::Integration(key), Some(&token.access_token)) {
                eprintln!("gud: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "login": login }));
            }
            println!("signed in to {} as {login}", provider.display());
            0
        }
        _ => {
            // "disconnect" (validated in args.rs)
            if let Err(e) = settings.set_secret(Login::Integration(key), None) {
                eprintln!("gud: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "connected": false }));
            }
            println!("{key} disconnected");
            0
        }
    }
}

/// Build a [`gud_integrations::JiraAdapter`] from the stored settings +
/// token. Every `jira` data subcommand starts here; the error text is
/// the actionable "connect first" hint.
fn jira_adapter(settings: &Settings) -> Result<gud_integrations::JiraAdapter, String> {
    let token = settings.secret(Login::Integration("jira")).map_err(|e| e.to_string())?.ok_or_else(|| {
        "Jira is not connected — run `gud jira connect <token> --url <site> [--email <email>]` (or Settings → Integrations in the app)".to_string()
    })?;
    let site = settings
        .jira
        .site_url
        .clone()
        .ok_or("Jira is not connected — no site URL stored; run `gud jira disconnect` and reconnect")?;
    gud_integrations::JiraAdapter::new(site, settings.jira.email.clone(), token).map_err(|e| e.to_string())
}

/// `gud jira …`: the first issue-tracker command group.
/// Account-level AND repo-free — Jira connects independently of any
/// repo, so nothing here resolves an origin. Default list scope =
/// mine + open.
async fn cmd_jira(parsed: &args::ParsedArgs) -> i32 {
    // Once for all: another profile can be active by the time a server has
    // answered, and this belongs to the one it was asked for.
    let mut settings = load_settings();
    match parsed.sub.as_deref().unwrap_or("status") {
        "status" => {
            // Local-only (mirrors the app's jira_status): no network,
            // instant.
            let connected = is_connected(&settings, "jira");
            if parsed.json {
                return emit_json(&serde_json::json!({
                    "connected": connected,
                    "site_url": settings.jira.site_url,
                    "email": settings.jira.email,
                }));
            }
            if let Some(url) = &settings.jira.site_url {
                println!("jira:      site:  {url}");
            }
            if let Some(email) = &settings.jira.email {
                println!("jira:      email: {email}");
            }
            if connected {
                println!("jira:      connected (token in the OS credential store)");
            } else {
                println!("jira:      not connected");
                println!("            run `gud jira connect <token> --url <site> [--email <email>]`");
                println!("            (or Settings → Integrations in the app)");
            }
            0
        }
        "connect" => {
            // `-` reads the first stdin line: keeps the token out of
            // shell history and process listings.
            let token = match parsed.target.as_deref() {
                Some("-") => {
                    let mut line = String::new();
                    if let Err(e) = std::io::stdin().read_line(&mut line) {
                        eprintln!("gud: cannot read stdin: {e}");
                        return 1;
                    }
                    line.trim().to_string()
                }
                Some(t) => t.to_string(),
                None => {
                    eprintln!("gud: usage: gud jira connect <token|-> --url <site> [--email <email>]");
                    return 2;
                }
            };
            if token.is_empty() {
                eprintln!("gud: empty token");
                return 1;
            }
            // Validate against the real API BEFORE storing (app
            // contract): whoami first, keyring + settings
            // second. The Cloud email requirement was checked in
            // args.rs.
            let site = parsed.url.clone().unwrap_or_default();
            let email = parsed.email.clone();
            let adapter = match gud_integrations::JiraAdapter::new(site.clone(), email.clone(), token.clone())
            {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let login = match adapter.whoami().await {
                Ok(u) => u.login,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            // Normalize (trim, strip trailing `/`) and persist:
            // settings.toml holds site + email (non-secret), the
            // keyring holds the token.
            let site = site.trim().trim_end_matches('/').to_string();
            let email = email.map(|e| e.trim().to_string()).filter(|e| !e.is_empty());
            let saved = change_login(
                &mut settings,
                Login::Integration("jira"),
                Some(&token),
                |s| &mut s.jira,
                |jira| {
                    jira.site_url = Some(site.clone());
                    jira.email = email;
                },
            );
            if let Err(e) = saved {
                eprintln!("gud: cannot save settings: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "login": login, "site_url": site }));
            }
            println!("connected to Jira ({site}) as {login}");
            0
        }
        "disconnect" => {
            let login = Login::Integration("jira");
            if let Err(e) =
                change_login(&mut settings, login, None, |s| &mut s.jira, |jira| *jira = Default::default())
            {
                eprintln!("gud: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "connected": false }));
            }
            println!("jira disconnected");
            0
        }
        "list" => {
            let adapter = match jira_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            // Default scope = mine + open: no
            // --state flag means open only; `--state all` drops the
            // status clause; `--all` widens the assignee scope.
            let state = match parsed.state.as_deref() {
                Some("all") => None,
                Some("closed") => Some(IssueState::Closed),
                _ => Some(IssueState::Open),
            };
            let query = IssueQuery {
                mine: !parsed.all,
                state,
                project: parsed.project.clone(),
                text: parsed.text.clone(),
            };
            let limit = match parsed.limit {
                None => 50,
                // `-n 0`: the adapter's single-page cap (it clamps to 100 regardless).
                Some(0) => 100,
                Some(n) => n,
            };
            let issues = match adapter.list_issues(&query, limit).await {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&issues);
            }
            if issues.is_empty() {
                println!("(no issues match the filter)");
                return 0;
            }
            let now = now_secs();
            for i in &issues {
                println!("{}", render::tracker_issue_line(i, now));
            }
            0
        }
        "view" => {
            let adapter = match jira_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            // get_issue expands transitions —
            // the detail view lists them for the next move.
            let issue = match adapter.get_issue(&key).await {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&issue);
            }
            print!("{}", render::tracker_issue_detail(&issue, now_secs()));
            0
        }
        "transitions" => {
            let adapter = match jira_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            let transitions = match adapter.list_transitions(&key).await {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&transitions);
            }
            if transitions.is_empty() {
                println!("(no transitions available for {key})");
                return 0;
            }
            for t in &transitions {
                println!("  {:>4}  {} → {}", t.id, t.name, t.to_status);
            }
            println!("apply one with `gud jira transition {key} <ID>`");
            0
        }
        "transition" => {
            let adapter = match jira_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            let id = parsed.target_id.clone().unwrap_or_default();
            if let Err(e) = adapter.transition_issue(&key, &id).await {
                eprintln!("gud: {e}");
                return 1;
            }
            // The POST returns no body (204) — confirm by re-reading
            // the issue so the user sees the new status. A failed
            // confirmation read must not fail the command: the
            // transition already landed (fire-and-confirm).
            match adapter.get_issue(&key).await {
                Ok(issue) => {
                    if parsed.json {
                        return emit_json(&serde_json::json!({
                            "key": issue.key,
                            "status": issue.status,
                            "state": issue.state,
                        }));
                    }
                    let state = match issue.state {
                        IssueState::Open => "open",
                        IssueState::Closed => "closed",
                    };
                    println!("moved {} to {} ({state})", issue.key, issue.status);
                }
                Err(_) => {
                    if parsed.json {
                        return emit_json(&serde_json::json!({ "key": key, "transition": id }));
                    }
                    println!("applied transition {id} to {key}");
                }
            }
            0
        }
        "comment" => {
            let adapter = match jira_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            // Body = the words after the key.
            let body = parsed.body_words.join(" ");
            let comment = match adapter.add_comment(&key, &body).await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&comment);
            }
            println!("commented on {} as {}", key, comment.author.login);
            0
        }
        other => {
            // Defensive: args.rs validates the subcommand list.
            eprintln!("gud: unknown `jira` subcommand: {other}");
            2
        }
    }
}

/// Build a [`gud_integrations::TrelloAdapter`] from the stored
/// settings + token. Every `trello` data subcommand starts here; the
/// error text is the actionable "connect first" hint.
fn trello_adapter(settings: &Settings) -> Result<gud_integrations::TrelloAdapter, String> {
    let token = settings.secret(Login::Integration("trello")).map_err(|e| e.to_string())?.ok_or_else(|| {
        "Trello is not connected — run `gud trello connect <token> --key <api-key>` (or Settings → Integrations in the app)".to_string()
    })?;
    let api_key = settings.trello.api_key.clone().ok_or(
        "Trello is not connected — no API key stored; run `gud trello disconnect` and reconnect with --key",
    )?;
    gud_integrations::TrelloAdapter::new(api_key, token).map_err(|e| e.to_string())
}

/// `gud trello …`: the second issue-tracker command group.
/// Account-level AND repo-free like jira. Boards are the scope, a
/// card's list is its status. Default list scope = open; no "mine" — cards
/// have members, not assignees.
async fn cmd_trello(parsed: &args::ParsedArgs) -> i32 {
    // Once for all: another profile can be active by the time a server has
    // answered, and this belongs to the one it was asked for.
    let mut settings = load_settings();
    match parsed.sub.as_deref().unwrap_or("status") {
        "status" => {
            // Local-only (mirrors the app's trello_status): no
            // network, instant.
            let connected = is_connected(&settings, "trello");
            if parsed.json {
                return emit_json(&serde_json::json!({
                    "connected": connected,
                    "api_key": settings.trello.api_key,
                }));
            }
            if let Some(key) = &settings.trello.api_key {
                println!("trello:    api key: {key}");
            }
            if connected {
                println!("trello:    connected (token in the OS credential store)");
            } else {
                println!("trello:    not connected");
                println!("            run `gud trello connect <token> --key <api-key>`");
                println!("            (or Settings → Integrations in the app)");
            }
            0
        }
        "connect" => {
            // `-` reads the first stdin line: keeps the token out of
            // shell history and process listings.
            let token = match parsed.target.as_deref() {
                Some("-") => {
                    let mut line = String::new();
                    if let Err(e) = std::io::stdin().read_line(&mut line) {
                        eprintln!("gud: cannot read stdin: {e}");
                        return 1;
                    }
                    line.trim().to_string()
                }
                Some(t) => t.to_string(),
                None => {
                    eprintln!("gud: usage: gud trello connect <token|-> --key <api-key>");
                    return 2;
                }
            };
            if token.is_empty() {
                eprintln!("gud: empty token");
                return 1;
            }
            // API key: --key wins, else the stored one (the key is
            // public-by-Trello's-own-docs, so
            // reusing it across connects is fine). args.rs already
            // required one of the two.
            let api_key = match parsed.key.clone().or_else(|| settings.trello.api_key.clone()) {
                Some(k) => k.trim().to_string(),
                None => {
                    eprintln!("gud: `trello connect` needs --key <api-key>");
                    return 2;
                }
            };
            // Validate against the real API BEFORE storing (app
            // contract): whoami first, settings + keyring
            // second.
            let adapter = match gud_integrations::TrelloAdapter::new(api_key.clone(), token.clone()) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let login = match adapter.whoami().await {
                Ok(u) => u.login,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let trello = Login::Integration("trello");
            let part: fn(&mut Settings) -> &mut Option<String> = |s| &mut s.trello.api_key;
            if let Err(e) =
                change_login(&mut settings, trello, Some(&token), part, |key| *key = Some(api_key))
            {
                eprintln!("gud: cannot save settings: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "login": login }));
            }
            println!("connected to Trello as {login}");
            0
        }
        "disconnect" => {
            let part: fn(&mut Settings) -> &mut Option<String> = |s| &mut s.trello.api_key;
            if let Err(e) =
                change_login(&mut settings, Login::Integration("trello"), None, part, |key| *key = None)
            {
                eprintln!("gud: cannot save settings: {e}");
                return 1;
            }
            if parsed.json {
                return emit_json(&serde_json::json!({ "connected": false }));
            }
            println!("trello disconnected");
            0
        }
        "boards" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let boards = match adapter.boards().await {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&boards);
            }
            if boards.is_empty() {
                println!("(no boards — create one at https://trello.com)");
                return 0;
            }
            for b in &boards {
                println!("  {}  {}", b.id, b.name);
            }
            println!("list cards with `gud trello list --board <id>`");
            0
        }
        "list" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            // Default scope = open; `--state
            // all` merges open + closed client-side. The board is the
            // scope: the adapter errors with an actionable hint when
            // --board is missing.
            let state = match parsed.state.as_deref() {
                Some("all") => None,
                Some("closed") => Some(IssueState::Closed),
                _ => Some(IssueState::Open),
            };
            let query = IssueQuery {
                mine: false, // cards have members, not assignees
                state,
                project: parsed.board.clone(),
                text: parsed.text.clone(),
            };
            let limit = match parsed.limit {
                None => 50,
                // `-n 0`: the adapter's single-page cap (it clamps regardless).
                Some(0) => 100,
                Some(n) => n,
            };
            let issues = match adapter.list_issues(&query, limit).await {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&issues);
            }
            if issues.is_empty() {
                println!("(no cards match the filter)");
                return 0;
            }
            let now = now_secs();
            for i in &issues {
                println!("{}", render::tracker_issue_line(i, now));
            }
            0
        }
        "view" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            // get_issue expands transitions — the
            // detail view lists the board's other lists for the next
            // move.
            let issue = match adapter.get_issue(&key).await {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&issue);
            }
            print!("{}", render::tracker_issue_detail(&issue, now_secs()));
            0
        }
        "lists" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            let transitions = match adapter.list_transitions(&key).await {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&transitions);
            }
            if transitions.is_empty() {
                println!("(no other lists on this board)");
                return 0;
            }
            for t in &transitions {
                println!("  {}  {}", t.id, t.name);
            }
            println!("move the card with `gud trello move {key} <LIST>`");
            0
        }
        "move" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            let id = parsed.target_id.clone().unwrap_or_default();
            if let Err(e) = adapter.transition_issue(&key, &id).await {
                eprintln!("gud: {e}");
                return 1;
            }
            // The PUT returns the card, but confirm by re-reading it
            // so the user sees the new list. A failed confirmation
            // read must not fail the command: the move already landed
            // (fire-and-confirm, the Jira precedent).
            match adapter.get_issue(&key).await {
                Ok(issue) => {
                    if parsed.json {
                        return emit_json(&serde_json::json!({
                            "key": issue.key,
                            "status": issue.status,
                            "state": issue.state,
                        }));
                    }
                    let state = match issue.state {
                        IssueState::Open => "open",
                        IssueState::Closed => "closed",
                    };
                    println!("moved {} to {} ({state})", issue.key, issue.status);
                }
                Err(_) => {
                    if parsed.json {
                        return emit_json(&serde_json::json!({ "key": key, "list": id }));
                    }
                    println!("moved {key} to list {id}");
                }
            }
            0
        }
        "comments" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            let Discussion { comments, has_more } = match adapter.list_comments(&key).await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&comments);
            }
            if comments.is_empty() {
                println!("(no comments on {key})");
                return 0;
            }
            if has_more {
                println!("(only the newest {} comments)", comments.len());
            }
            let now = now_secs();
            for c in &comments {
                println!("  {} ({}): {}", c.author.login, render::iso_age(&c.created_at, now), c.body);
            }
            0
        }
        "comment" => {
            let adapter = match trello_adapter(&settings) {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            let key = parsed.issue_key.clone().unwrap_or_default();
            // Body = the words after the card id.
            let body = parsed.body_words.join(" ");
            let comment = match adapter.add_comment(&key, &body).await {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("gud: {e}");
                    return 1;
                }
            };
            if parsed.json {
                return emit_json(&comment);
            }
            println!("commented on {} as {}", key, comment.author.login);
            0
        }
        other => {
            // Defensive: args.rs validates the subcommand list.
            eprintln!("gud: unknown `trello` subcommand: {other}");
            2
        }
    }
}

/// Get a token by approving GitGud in the browser. Instructions go to stderr,
/// so `--json` output stays clean.
async fn browser_sign_in(
    provider: HostProvider,
    client_id: &str,
) -> Result<gud_integrations::oauth::OAuthToken, gud_integrations::IntegrationsError> {
    use gud_integrations::oauth;
    // Headless and locked-down machines: the address is enough to go on.
    let open = |url: &str| {
        if let Err(e) = gud_terminal::open_url(url) {
            eprintln!("gud: cannot open the browser automatically ({e}); open this URL:\n{url}");
        }
    };
    if provider == HostProvider::Github {
        let code = oauth::request_device_code(client_id).await?;
        eprintln!("Your code: {}", code.user_code);
        eprintln!("Enter it at {} (waiting up to {} minutes)", code.verification_uri, code.expires_in / 60);
        open(&code.verification_uri);
        return oauth::wait_for_device(client_id, &code).await;
    }
    let pkce = oauth::Pkce::generate();
    let url = oauth::authorize_url(provider.provider(), client_id, &pkce)?;
    eprintln!("Opening your browser to sign in to {}… (waiting up to 10 minutes)", provider.display());
    open(&url);
    let code = oauth::wait_for_redirect(
        oauth::OAUTH_CALLBACK_PORT,
        &pkce.state,
        std::time::Duration::from_secs(600),
    )
    .await?;
    oauth::exchange_token(provider.provider(), client_id, &code, &pkce.verifier).await
}

fn emit_json<T: serde::Serialize>(value: &T) -> i32 {
    match serde_json::to_string(value) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => {
            eprintln!("gud: {e}");
            1
        }
    }
}

/// Repo root containing `path` (walks up from files/dirs; None if none).
pub fn find_repo(start: &Path) -> Option<PathBuf> {
    let base = if start.is_file() { start.parent()? } else { start };
    let mut cur = base.canonicalize().ok()?;
    // canonicalize() yields `\\?\C:\...` verbatim paths on Windows; strip the
    // prefix so user-facing output and IPC payloads stay clean.
    // (String-level: the verbatim prefix carries the drive in its component,
    // so Path::strip_prefix(r"\\?\") does not match. UNC verbatim `\\?\UNC\`
    // needs separate handling — Phase 2.)
    #[cfg(windows)]
    {
        let s = cur.to_string_lossy().into_owned();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            cur = PathBuf::from(rest);
        }
    }
    loop {
        if cur.join(".git").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

async fn open_in_app(repo: &Path, hidden: bool, json: bool) -> i32 {
    let Some(port) = gud_ipc::portfile::read() else {
        eprintln!("gud: GitGud is not running");
        return if hidden { 1 } else { fallback_status(repo, json).await };
    };
    let mut client = match SocketClient::connect(port, DOMAIN_CLI).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("gud: could not connect to GitGud on port {port}: {e}");
            return if hidden { 1 } else { fallback_status(repo, json).await };
        }
    };
    let request = serde_json::json!({ "type": "open_repo", "path": repo.display().to_string() });
    match client.request(&request).await {
        Ok(resp) => {
            if let Some(err) = resp.get("e").and_then(|e| e.as_str()) {
                eprintln!("gud: {err}");
                1
            } else if json {
                println!("{}", serde_json::json!({ "opened": repo.display().to_string() }));
                0
            } else {
                println!("opened {} in GitGud", repo.display());
                0
            }
        }
        Err(e) => {
            eprintln!("gud: socket error: {e}");
            if hidden {
                1
            } else {
                fallback_status(repo, json).await
            }
        }
    }
}

async fn fallback_status(repo: &Path, json: bool) -> i32 {
    eprintln!("gud: showing local status instead");
    print_status(repo, json).await
}

async fn print_status(repo: &Path, json: bool) -> i32 {
    let exec = gud_git::GitExecutor::system();
    match ops::status::status(&exec, repo).await {
        Ok(rep) => {
            if json {
                match serde_json::to_string(&rep) {
                    Ok(s) => println!("{s}"),
                    Err(e) => {
                        eprintln!("gud: {e}");
                        return 1;
                    }
                }
                return 0;
            }
            println!("repo:     {}", repo.display());
            match &rep.branch {
                Some(b) => println!("branch:   {b}"),
                None => println!("branch:   (detached)"),
            }
            if let Some(up) = &rep.upstream {
                println!("upstream: {up} (+{}/-{})", rep.ahead, rep.behind);
            }
            if rep.entries.is_empty() {
                println!("clean");
            } else {
                for e in &rep.entries {
                    println!("  {}", format_entry(e));
                }
            }
            0
        }
        Err(e) => {
            eprintln!("gud: {e}");
            1
        }
    }
}

fn format_entry(e: &ops::StatusEntry) -> String {
    match e {
        ops::StatusEntry::Untracked { path } => format!("?? {path}"),
        ops::StatusEntry::Ignored { path } => format!("!! {path}"),
        ops::StatusEntry::Modified { xy, path } => format!("{} {path}", xy.trim_end()),
        ops::StatusEntry::Renamed { xy, score, path, orig_path } => {
            format!("{} {path} (from {orig_path}, {score})", xy.trim_end())
        }
        ops::StatusEntry::Conflicted { xy, path } => format!("{} {path}", xy.trim_end()),
    }
}
