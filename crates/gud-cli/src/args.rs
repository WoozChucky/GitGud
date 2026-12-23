//! `gud` CLI argument parsing
//! (positional target + `--path` + `--uri`; `--hidden` for
//! automation). Phase 5a: `graph`/`setup`/`version` commands,
//! `--json` machine output, `--gitgud` (open the graph in the app),
//! `-n/--limit`. Phase 5d:
//! two-level `pr`/`issue`/`github` commands with `--state`/`--method`/`-m`.
//! Phase 5j: `completion <bash|zsh|fish|powershell>`. Phase 5l: `gitlab
//! status|connect|disconnect` + provider-aware
//! `pr`/`issue` (github.com OR gitlab.com origins). Phase 6h:
//! `bitbucket status|connect|disconnect` (app-password auth; cloud-only).
//! Phase 6i: `azure status|connect|disconnect` (PAT auth;
//! cloud-only, no `login` — OAuth is deferred). Phase 6j:
//! `jira status|connect|disconnect|list|view|transitions|transition|
//! comment` — the first issue-tracker command (API token / PAT auth;
//! OAuth 3LO deferred, so there is no `login`). Phase 6k:
//! `trello status|connect|disconnect|boards|list|view|lists|move|
//! comments|comment` — boards as scope, lists as status (API key +
//! user token; Trello has no OAuth app flow to defer).

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Command {
    #[default]
    Open,
    Status,
    Graph,
    Setup,
    Version,
    /// `pr list|view|comment|merge` (GitHub/GitLab).
    Pr,
    /// `issue list`.
    Issue,
    /// `github status|connect|disconnect` (no repo needed).
    Github,
    /// `gitlab status|connect|disconnect`.
    Gitlab,
    /// `bitbucket status|connect|disconnect` (app-password
    /// auth only — OAuth is deferred, so there is no `login`).
    Bitbucket,
    /// `azure status|connect|disconnect` (PAT auth only —
    /// OAuth is deferred, so there is no `login`).
    Azure,
    /// `codeberg status|connect|disconnect` (access token).
    Codeberg,
    /// `jira status|connect|disconnect|list|view|transitions|
    /// transition|comment` (API token / PAT auth only —
    /// OAuth 3LO is deferred, so there is no `login`). The first
    /// issue-tracker command: no repo, no origin detection.
    Jira,
    /// `trello status|connect|disconnect|boards|list|view|lists|
    /// move|comments|comment` (API key + user token —
    /// Trello has no OAuth app-registration flow to defer). The
    /// second issue-tracker command: no repo, no origin detection.
    Trello,
    /// `completion <bash|zsh|fish|powershell>`.
    Completion,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedArgs {
    pub command: Command,
    pub target: Option<String>,
    pub hidden: bool,
    /// `--json` flag or `GUD_OUTPUT=json`: machine
    /// output on stdout for every command.
    pub json: bool,
    /// `--no-color`: never ANSI-colorize even on a TTY.
    pub no_color: bool,
    /// `graph --gitgud`: open in the desktop app instead of terminal.
    pub open_in_app: bool,
    /// `-n/--limit` row cap for `graph` (0 = all) and list commands.
    pub limit: Option<usize>,
    /// Subcommand word after `pr`/`issue`/`github`.
    pub sub: Option<String>,
    /// PR number for `pr view|comment|merge`.
    pub number: Option<u64>,
    /// `--state` (pr: open|merged|closed; issue: open|closed).
    pub state: Option<String>,
    /// `--method` (pr merge: merge|squash|rebase).
    pub method: Option<String>,
    /// `-m/--message` (pr comment body).
    pub message: Option<String>,
    /// `--client-id` (github/gitlab login: OAuth app client ID).
    pub client_id: Option<String>,
    /// `--server-url` (github/gitlab connect: self-hosted server root
    /// URL, persisted to settings).
    pub server_url: Option<String>,
    /// `--url` (jira connect: Jira site root, e.g.
    /// `https://acme.atlassian.net`).
    pub url: Option<String>,
    /// `--email` (jira connect: Jira Cloud account email — the
    /// Basic-auth username; required for `*.atlassian.net` sites).
    pub email: Option<String>,
    /// `--org` (azure connect: the organization the token was made for).
    pub org: Option<String>,
    /// `--all` (jira list: widen past "assigned to me").
    pub all: bool,
    /// `--project` (jira list: project key filter).
    pub project: Option<String>,
    /// `--text` (jira list: summary text filter; trello list:
    /// client-side card name/description filter).
    pub text: Option<String>,
    /// `--key` (trello connect: the API key from
    /// `https://trello.com/app-key` — public-by-Trello's-own-docs).
    pub key: Option<String>,
    /// `--board` (trello list: board id — the scope, required;
    /// `gud trello boards` lists them).
    pub board: Option<String>,
    /// Issue key for `jira view|transitions|transition|comment` and
    /// `trello view|lists|move|comment` (string — Jira keys are
    /// `GUD-123`, Trello ids are 24-char hex).
    pub issue_key: Option<String>,
    /// Second positional id for `jira transition <KEY> <ID>` and
    /// `trello move <CARD> <LIST>` (transition id / list id).
    pub target_id: Option<String>,
    /// Body words for `jira comment <KEY> <body…>` and `trello
    /// comment <CARD> <body…>` (joined with spaces at run time).
    pub body_words: Vec<String>,
}

pub fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut parsed = ParsedArgs {
        json: std::env::var("GUD_OUTPUT").map(|v| v == "json").unwrap_or(false),
        ..ParsedArgs::default()
    };
    let mut command_set = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--version" | "-V" => {
                println!("gud {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            "--hidden" => parsed.hidden = true,
            "--json" => parsed.json = true,
            "--no-color" => parsed.no_color = true,
            "--gitgud" => parsed.open_in_app = true,
            "--path" => {
                i += 1;
                let v = args.get(i).ok_or("--path requires a value")?;
                parsed.target = Some(v.clone());
            }
            "--uri" => {
                i += 1;
                let v = args.get(i).ok_or("--uri requires a value")?;
                let path = parse_repo_uri(v)
                    .ok_or_else(|| format!("unsupported URI: {v} (expected gitgud://repo/<path>)"))?;
                parsed.target = Some(path.to_string_lossy().into_owned());
            }
            "-n" | "--limit" => {
                i += 1;
                let v = args.get(i).ok_or("--limit requires a value")?;
                parsed.limit = Some(v.parse().map_err(|_| format!("--limit expects a number, got {v}"))?);
            }
            "--state" => {
                i += 1;
                let v = args.get(i).ok_or("--state requires a value")?;
                parsed.state = Some(v.clone());
            }
            "--method" => {
                i += 1;
                let v = args.get(i).ok_or("--method requires a value")?;
                parsed.method = Some(v.clone());
            }
            "-m" | "--message" => {
                i += 1;
                let v = args.get(i).ok_or("--message requires a value")?;
                parsed.message = Some(v.clone());
            }
            "--client-id" => {
                i += 1;
                let v = args.get(i).ok_or("--client-id requires a value")?;
                parsed.client_id = Some(v.clone());
            }
            "--server-url" => {
                i += 1;
                let v = args.get(i).ok_or("--server-url requires a value")?;
                parsed.server_url = Some(v.clone());
            }
            "--url" => {
                i += 1;
                let v = args.get(i).ok_or("--url requires a value")?;
                parsed.url = Some(v.clone());
            }
            "--email" => {
                i += 1;
                let v = args.get(i).ok_or("--email requires a value")?;
                parsed.email = Some(v.clone());
            }
            "--org" => {
                i += 1;
                let v = args.get(i).ok_or("--org requires a value")?;
                parsed.org = Some(v.clone());
            }
            "--all" => parsed.all = true,
            "--project" => {
                i += 1;
                let v = args.get(i).ok_or("--project requires a value")?;
                parsed.project = Some(v.clone());
            }
            "--text" => {
                i += 1;
                let v = args.get(i).ok_or("--text requires a value")?;
                parsed.text = Some(v.clone());
            }
            "--key" => {
                i += 1;
                let v = args.get(i).ok_or("--key requires a value")?;
                parsed.key = Some(v.clone());
            }
            "--board" => {
                i += 1;
                let v = args.get(i).ok_or("--board requires a value")?;
                parsed.board = Some(v.clone());
            }
            "open" | "status" | "graph" | "setup" | "version" | "pr" | "issue" | "github" | "gitlab"
            | "bitbucket" | "azure" | "codeberg" | "jira" | "trello" | "completion"
                if !command_set =>
            {
                parsed.command = match a {
                    "open" => Command::Open,
                    "status" => Command::Status,
                    "graph" => Command::Graph,
                    "setup" => Command::Setup,
                    "pr" => Command::Pr,
                    "issue" => Command::Issue,
                    "github" => Command::Github,
                    "gitlab" => Command::Gitlab,
                    "bitbucket" => Command::Bitbucket,
                    "azure" => Command::Azure,
                    "codeberg" => Command::Codeberg,
                    "jira" => Command::Jira,
                    "trello" => Command::Trello,
                    "completion" => Command::Completion,
                    _ => Command::Version,
                };
                command_set = true;
            }
            // A lone "-" is a positional (stdin marker for
            // `github connect -` / `gitlab connect -` /
            // `bitbucket connect -` / `azure connect -` / `jira
            // connect -`), not a flag.
            s if s.starts_with('-') && s != "-" => return Err(format!("unknown flag: {s}")),
            _ => {
                // Two-level commands: the first bare word after
                // `pr`/`issue`/`github`/`gitlab`/`bitbucket`/`azure`/
                // `jira` is the subcommand; for `pr view|comment|merge`
                // the next bare word is the PR number; any remaining bare
                // word is the repo target.
                if matches!(
                    parsed.command,
                    Command::Pr
                        | Command::Issue
                        | Command::Github
                        | Command::Gitlab
                        | Command::Bitbucket
                        | Command::Azure
                        | Command::Codeberg
                        | Command::Jira
                        | Command::Trello
                        | Command::Completion
                ) && parsed.sub.is_none()
                {
                    parsed.sub = Some(a.to_string());
                } else if parsed.command == Command::Pr
                    && matches!(parsed.sub.as_deref(), Some("view") | Some("comment") | Some("merge"))
                    && parsed.number.is_none()
                {
                    parsed.number =
                        Some(a.parse().map_err(|_| format!("expected a pull-request number, got {a}"))?);
                } else if parsed.command == Command::Jira {
                    // Jira positionals: `connect
                    // <token|->` uses the target; view/transitions/
                    // transition/comment take the issue key first, then
                    // transition takes the id and comment takes the body
                    // words.
                    match parsed.sub.as_deref() {
                        Some("connect") => {
                            if parsed.target.is_some() {
                                return Err(format!("unexpected argument: {a}"));
                            }
                            parsed.target = Some(a.to_string());
                        }
                        Some("view") | Some("transitions") => {
                            if parsed.issue_key.is_some() {
                                return Err(format!("unexpected argument: {a}"));
                            }
                            parsed.issue_key = Some(a.to_string());
                        }
                        Some("transition") => {
                            if parsed.issue_key.is_none() {
                                parsed.issue_key = Some(a.to_string());
                            } else if parsed.target_id.is_none() {
                                parsed.target_id = Some(a.to_string());
                            } else {
                                return Err(format!("unexpected argument: {a}"));
                            }
                        }
                        Some("comment") => {
                            if parsed.issue_key.is_none() {
                                parsed.issue_key = Some(a.to_string());
                            } else {
                                parsed.body_words.push(a.to_string());
                            }
                        }
                        _ => return Err(format!("unexpected argument: {a}")),
                    }
                } else if parsed.command == Command::Trello {
                    // Trello positionals: `connect
                    // <token|->` uses the target; view/lists/comments
                    // take the card id; move takes card + list;
                    // comment takes the card then the body words.
                    match parsed.sub.as_deref() {
                        Some("connect") => {
                            if parsed.target.is_some() {
                                return Err(format!("unexpected argument: {a}"));
                            }
                            parsed.target = Some(a.to_string());
                        }
                        Some("view") | Some("lists") | Some("comments") => {
                            if parsed.issue_key.is_some() {
                                return Err(format!("unexpected argument: {a}"));
                            }
                            parsed.issue_key = Some(a.to_string());
                        }
                        Some("move") => {
                            if parsed.issue_key.is_none() {
                                parsed.issue_key = Some(a.to_string());
                            } else if parsed.target_id.is_none() {
                                parsed.target_id = Some(a.to_string());
                            } else {
                                return Err(format!("unexpected argument: {a}"));
                            }
                        }
                        Some("comment") => {
                            if parsed.issue_key.is_none() {
                                parsed.issue_key = Some(a.to_string());
                            } else {
                                parsed.body_words.push(a.to_string());
                            }
                        }
                        _ => return Err(format!("unexpected argument: {a}")),
                    }
                } else if parsed.target.is_some() {
                    return Err(format!("unexpected argument: {a}"));
                } else {
                    parsed.target = Some(a.to_string());
                }
            }
        }
        i += 1;
    }
    validate(&parsed)?;
    Ok(parsed)
}

/// Subcommand/flag validation: required subs, numbers, bodies and
/// enum membership — all checked here so `run()` can trust the struct.
fn validate(parsed: &ParsedArgs) -> Result<(), String> {
    match parsed.command {
        Command::Pr => {
            let sub = parsed.sub.as_deref().ok_or("`pr` needs a subcommand: list, view, comment, merge")?;
            match sub {
                "list" => {}
                "view" | "merge" => {
                    if parsed.number.is_none() {
                        return Err(format!("`pr {sub}` needs a pull-request number"));
                    }
                }
                "comment" => {
                    if parsed.number.is_none() {
                        return Err("`pr comment` needs a pull-request number".into());
                    }
                    if parsed.message.is_none() {
                        return Err("`pr comment` needs -m <body>".into());
                    }
                }
                other => {
                    return Err(format!(
                        "unknown `pr` subcommand: {other} (expected list, view, comment, merge)"
                    ))
                }
            }
            if let Some(st) = &parsed.state {
                if !matches!(st.as_str(), "open" | "merged" | "closed") {
                    return Err(format!("`pr --state` expects open, merged or closed, got {st}"));
                }
            }
            if let Some(m) = &parsed.method {
                if sub != "merge" {
                    return Err("--method is only valid for `pr merge`".into());
                }
                if !matches!(m.as_str(), "merge" | "squash" | "rebase") {
                    return Err(format!("`--method` expects merge, squash or rebase, got {m}"));
                }
            }
        }
        Command::Issue => {
            let sub = parsed.sub.as_deref().ok_or("`issue` needs a subcommand: list")?;
            if sub != "list" {
                return Err(format!("unknown `issue` subcommand: {sub} (expected list)"));
            }
            if let Some(st) = &parsed.state {
                if !matches!(st.as_str(), "open" | "closed") {
                    return Err(format!("`issue --state` expects open or closed, got {st}"));
                }
            }
        }
        Command::Github => {
            let sub = parsed
                .sub
                .as_deref()
                .ok_or("`github` needs a subcommand: status, connect, login, disconnect")?;
            if !matches!(sub, "status" | "connect" | "login" | "disconnect") {
                return Err(format!(
                    "unknown `github` subcommand: {sub} (expected status, connect, login, disconnect)"
                ));
            }
            hosting_flag_checks(parsed, sub, "github")?;
        }
        Command::Gitlab => {
            let sub = parsed
                .sub
                .as_deref()
                .ok_or("`gitlab` needs a subcommand: status, connect, login, disconnect")?;
            if !matches!(sub, "status" | "connect" | "login" | "disconnect") {
                return Err(format!(
                    "unknown `gitlab` subcommand: {sub} (expected status, connect, login, disconnect)"
                ));
            }
            hosting_flag_checks(parsed, sub, "gitlab")?;
        }
        Command::Bitbucket => {
            let sub =
                parsed.sub.as_deref().ok_or("`bitbucket` needs a subcommand: status, connect, disconnect")?;
            if !matches!(sub, "status" | "connect" | "disconnect") {
                return Err(format!(
                    "unknown `bitbucket` subcommand: {sub} (expected status, connect, disconnect)"
                ));
            }
            // OAuth is deferred for Bitbucket —
            // there is no `login`, and the GitHub/GitLab-scoped flags
            // get actionable pointers instead of generic errors.
            if parsed.client_id.is_some() {
                return Err(
                    "--client-id is only valid for `github login` / `gitlab login` — Bitbucket uses app passwords (`gud bitbucket connect <app-password>`)".into()
                );
            }
            if parsed.server_url.is_some() {
                return Err(
                    "--server-url is only valid for `github connect` / `gitlab connect` — Bitbucket is cloud-only (bitbucket.org)".into()
                );
            }
        }
        Command::Azure => {
            let sub =
                parsed.sub.as_deref().ok_or("`azure` needs a subcommand: status, connect, disconnect")?;
            if !matches!(sub, "status" | "connect" | "disconnect") {
                return Err(format!(
                    "unknown `azure` subcommand: {sub} (expected status, connect, disconnect)"
                ));
            }
            // OAuth is deferred for Azure DevOps —
            // there is no `login`, and the GitHub/GitLab-scoped flags
            // get actionable pointers instead of generic errors.
            if parsed.client_id.is_some() {
                return Err(
                    "--client-id is only valid for `github login` / `gitlab login` — Azure DevOps uses personal access tokens (`gud azure connect <pat> --org <organization>`)".into()
                );
            }
            if parsed.server_url.is_some() {
                return Err(
                    "--server-url is only valid for `github connect` / `gitlab connect` — Azure DevOps is cloud-only (dev.azure.com; Azure DevOps Server is not supported)".into()
                );
            }
            if (sub == "connect") != parsed.org.is_some() {
                return Err(if sub == "connect" {
                    "`azure connect` needs the organization the token was made for: `--org <name>`".into()
                } else {
                    "--org is only valid for `azure connect`".into()
                });
            }
        }
        Command::Codeberg => {
            let sub =
                parsed.sub.as_deref().ok_or("`codeberg` needs a subcommand: status, connect, disconnect")?;
            if !matches!(sub, "status" | "connect" | "disconnect") {
                return Err(format!(
                    "unknown `codeberg` subcommand: {sub} (expected status, connect, disconnect)"
                ));
            }
            if parsed.client_id.is_some() {
                return Err("--client-id is only valid for `github login` / `gitlab login` — Codeberg uses access tokens (`gud codeberg connect <token>`)".into());
            }
            if parsed.server_url.is_some() {
                return Err("--server-url is only valid for `github connect` / `gitlab connect` — `codeberg` means codeberg.org".into());
            }
        }
        Command::Jira => {
            let sub = parsed.sub.as_deref().ok_or(
                "`jira` needs a subcommand: status, connect, disconnect, list, view, transitions, transition, comment",
            )?;
            match sub {
                "status" | "disconnect" => {}
                "connect" => {
                    if parsed.target.is_none() {
                        return Err(
                            "usage: gud jira connect <token|-> --url <site> [--email <email>]".into(),
                        );
                    }
                    let site = parsed.url.as_deref().unwrap_or("").trim().trim_end_matches('/');
                    if site.is_empty() {
                        return Err(
                            "`jira connect` needs --url <site> (e.g. https://acme.atlassian.net or https://jira.corp.example)".into()
                        );
                    }
                    // Cloud sites need the account email (the
                    // Basic-auth username) — checked before the
                    // request, not by a failed API call.
                    if site.ends_with(".atlassian.net") && parsed.email.is_none() {
                        return Err(
                            "`jira connect` for *.atlassian.net needs --email <account email> (Jira Cloud authenticates with email + API token)".into()
                        );
                    }
                }
                "list" => {
                    if let Some(st) = &parsed.state {
                        if !matches!(st.as_str(), "open" | "closed" | "all") {
                            return Err(format!(
                                "`jira list --state` expects open, closed or all, got {st}"
                            ));
                        }
                    }
                }
                "view" | "transitions" => {
                    if parsed.issue_key.is_none() {
                        return Err(format!("`jira {sub}` needs an issue key (e.g. GUD-123)"));
                    }
                }
                "transition" => {
                    if parsed.issue_key.is_none() || parsed.target_id.is_none() {
                        return Err(
                            "`jira transition` needs an issue key and a transition id (`gud jira transitions <KEY>` lists them)".into()
                        );
                    }
                }
                "comment" => {
                    if parsed.issue_key.is_none() {
                        return Err(
                            "`jira comment` needs an issue key (e.g. `gud jira comment GUD-123 <body>)".into()
                        );
                    }
                    if parsed.body_words.is_empty() {
                        return Err("`jira comment` needs a body (the words after the issue key)".into());
                    }
                }
                other => {
                    return Err(format!(
                        "unknown `jira` subcommand: {other} (expected status, connect, disconnect, list, view, transitions, transition, comment)"
                    ))
                }
            }
            // Flag scope.
            if parsed.url.is_some() && sub != "connect" {
                return Err("--url is only valid for `jira connect`".into());
            }
            if parsed.email.is_some() && sub != "connect" {
                return Err("--email is only valid for `jira connect`".into());
            }
            if (parsed.all || parsed.project.is_some() || parsed.text.is_some()) && sub != "list" {
                return Err("--all/--project/--text are only valid for `jira list`".into());
            }
            if parsed.state.is_some() && sub != "list" {
                return Err("--state is only valid for `jira list`".into());
            }
            if parsed.message.is_some() {
                return Err(
                    "-m is only valid for `pr comment` — `gud jira comment <KEY> <body>` takes the body as words".into()
                );
            }
            // GitHub/GitLab-scoped flags get actionable pointers
            // (OAuth 3LO is deferred).
            if parsed.client_id.is_some() {
                return Err(
                    "--client-id is only valid for `github login` / `gitlab login` — Jira uses API tokens / PATs (`gud jira connect <token> --url <site>`)".into()
                );
            }
            if parsed.server_url.is_some() {
                return Err(
                    "--server-url is only valid for `github connect` / `gitlab connect` — Jira takes its site via `--url` (`gud jira connect <token> --url https://jira.corp.example`)".into()
                );
            }
        }
        Command::Trello => {
            let sub = parsed.sub.as_deref().ok_or(
                "`trello` needs a subcommand: status, connect, disconnect, boards, list, view, lists, move, comments, comment",
            )?;
            match sub {
                "status" | "disconnect" | "boards" => {}
                "connect" => {
                    if parsed.target.is_none() {
                        return Err(
                            "usage: gud trello connect <token> --key <api-key> (get the key at https://trello.com/app-key)".into()
                        );
                    }
                    // The API key may come from --key or from stored
                    // settings (public by
                    // Trello's own docs); the "neither" case is
                    // checked at run time so this stays hermetic.
                }
                "list" => {
                    if let Some(st) = &parsed.state {
                        if !matches!(st.as_str(), "open" | "closed" | "all") {
                            return Err(format!(
                                "`trello list --state` expects open, closed or all, got {st}"
                            ));
                        }
                    }
                }
                "view" | "lists" | "comments" => {
                    if parsed.issue_key.is_none() {
                        return Err(format!("`trello {sub}` needs a card id (`gud trello list --board <id>` shows them)"));
                    }
                }
                "move" => {
                    if parsed.issue_key.is_none() || parsed.target_id.is_none() {
                        return Err(
                            "`trello move` needs a card id and a list id (`gud trello lists <CARD>` lists them)".into()
                        );
                    }
                }
                "comment" => {
                    if parsed.issue_key.is_none() {
                        return Err(
                            "`trello comment` needs a card id (e.g. `gud trello comment <CARD> <body>)".into()
                        );
                    }
                    if parsed.body_words.is_empty() {
                        return Err("`trello comment` needs a body (the words after the card id)".into());
                    }
                }
                other => {
                    return Err(format!(
                        "unknown `trello` subcommand: {other} (expected status, connect, disconnect, boards, list, view, lists, move, comments, comment)"
                    ))
                }
            }
            // Flag scope.
            if parsed.key.is_some() && sub != "connect" {
                return Err("--key is only valid for `trello connect`".into());
            }
            if parsed.board.is_some() && sub != "list" {
                return Err(
                    "--board is only valid for `trello list` (`gud trello boards` shows your boards)".into(),
                );
            }
            if (parsed.all || parsed.project.is_some() || parsed.text.is_some() || parsed.state.is_some())
                && sub != "list"
            {
                return Err("--all/--project/--text/--state are only valid for `trello list`".into());
            }
            if parsed.url.is_some() || parsed.email.is_some() {
                return Err(
                    "--url/--email are only valid for `jira connect` — Trello needs an API key (--key), not a site URL".into()
                );
            }
            if parsed.message.is_some() {
                return Err(
                    "-m is only valid for `pr comment` — `gud trello comment <CARD> <body>` takes the body as words".into()
                );
            }
            if parsed.client_id.is_some() || parsed.server_url.is_some() {
                return Err(
                    "--client-id/--server-url are only valid for the hosting providers — Trello uses an API key + user token".into()
                );
            }
        }
        Command::Completion => {
            let shell =
                parsed.sub.as_deref().ok_or("`completion` needs a shell: bash, zsh, fish or powershell")?;
            if !matches!(shell, "bash" | "zsh" | "fish" | "powershell") {
                return Err(format!("unknown shell: {shell} (expected bash, zsh, fish or powershell)"));
            }
        }
        _ => {
            // Platform flags/subs leaking into non-platform commands.
            if parsed.state.is_some() || parsed.method.is_some() || parsed.message.is_some() {
                return Err("--state/--method/-m are only valid for pr/issue/github/gitlab commands".into());
            }
            if parsed.client_id.is_some() {
                return Err("--client-id is only valid for `github login` / `gitlab login`".into());
            }
            if parsed.server_url.is_some() {
                return Err("--server-url is only valid for `github connect` / `gitlab connect`".into());
            }
            if parsed.sub.is_some() || parsed.number.is_some() {
                return Err("unexpected subcommand".into());
            }
        }
    }
    Ok(())
}

/// Flag-scope checks shared by `github`/`gitlab`: `--client-id` belongs
/// to `login`, `--server-url` to `connect`, and
/// `login` takes no positional (the client ID comes from the flag or the
/// stored settings).
fn hosting_flag_checks(parsed: &ParsedArgs, sub: &str, provider: &str) -> Result<(), String> {
    if parsed.client_id.is_some() && sub != "login" {
        return Err(format!("--client-id is only valid for `{provider} login`"));
    }
    if parsed.server_url.is_some() && sub != "connect" {
        return Err(format!("--server-url is only valid for `{provider} connect`"));
    }
    if sub == "login" && parsed.target.is_some() {
        return Err(format!(
            "`{provider} login` takes no positional argument — use --client-id <id> (or a stored client ID)"
        ));
    }
    Ok(())
}

/// `gitgud://repo/<percent-encoded path>` → local path.
pub fn parse_repo_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("gitgud://repo/")?;
    if rest.is_empty() {
        return None;
    }
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    let path = PathBuf::from(decoded.replace('/', "\\"));
    #[cfg(not(windows))]
    let path = PathBuf::from(decoded);
    Some(path)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn print_help() {
    println!("gud — GitGud CLI\n");
    println!("USAGE:");
    println!("    gud [command] [target] [flags]\n");
    println!("COMMANDS:");
    println!("    open [path]     open a repo in the running GitGud app (default)");
    println!("    status [path]   print repo status (works without the app)");
    println!("    graph [path]    print the commit graph in the terminal");
    println!("    pr <sub>        pull requests (GitHub/GitLab)");
    println!("        list [path] [--state open|merged|closed] [-n N]");
    println!("        view <number> [path]");
    println!("        comment <number> [path] -m <body>");
    println!("        merge <number> [path] [--method merge|squash|rebase]");
    println!("    issue list [path] [--state open|closed] [-n N]");
    println!("    github status | connect <token|-> [--server-url <url>] | login | disconnect");
    println!("    gitlab status | connect <token|-> [--server-url <url>] | login | disconnect");
    println!("    bitbucket status | connect <app-password|-> | disconnect");
    println!("    azure status | connect <pat|-> --org <organization> | disconnect");
    println!("    codeberg status | connect <token|-> | disconnect");
    println!("    jira status | connect <token|-> --url <site> [--email <e>] | disconnect");
    println!("        list [--all] [--state open|closed|all] [--project KEY] [--text TEXT] [-n N]");
    println!("        view <KEY> | transitions <KEY> | transition <KEY> <ID> | comment <KEY> <body...>");
    println!("    trello status | connect <token|-> --key <api-key> | disconnect | boards");
    println!("        list --board <id> [--state open|closed|all] [--text TEXT] [-n N]");
    println!("        view <CARD> | lists <CARD> | move <CARD> <LIST> | comments <CARD> | comment <CARD> <body...>");
    println!("    setup           print local system configuration");
    println!("    version         print the version number");
    println!("    completion <shell>  print a shell completion script (bash|zsh|fish|powershell)\n");
    println!("GRAPH FLAGS:");
    println!("    -n, --limit <n> max rows (default 100; 0 = all)");
    println!("    --gitgud        open in GitGud Desktop instead of the terminal\n");
    println!("PLATFORM (pr/issue/github/gitlab/bitbucket/azure/codeberg):");
    println!("    need a github.com, gitlab.com, bitbucket.org, dev.azure.com");
    println!("    or codeberg.org origin remote and the matching stored");
    println!("    token — `gud github connect <token>` / `gud gitlab");
    println!("    connect <token>` / `gud bitbucket connect <app-password>");
    println!("    ` / `gud azure connect <pat> --org <organization>` /");
    println!("    `gud codeberg connect <token>` (`-` reads stdin), browser");
    println!("    sign-in `gud github login [--client-id <id>]`, or the app's");
    println!("    Settings → Integrations; tokens are shared.");
    println!("    Self-hosted servers (GitHub Enterprise / self-hosted");
    println!("    GitLab): `gud github connect <token> --server-url");
    println!("    https://git.corp.example` persists the server URL;");
    println!("    origins on that host then use it.\n");
    println!("JIRA (issue tracking):");
    println!("    connects independently of any repo (no origin needed).");
    println!("    Cloud: `gud jira connect <token> --url");
    println!("    https://acme.atlassian.net --email you@acme.example`");
    println!("    (Basic auth); Server/DC: `--url https://jira.corp.example`");
    println!("    with a PAT (Bearer). OAuth 3LO is deferred; tokens are");
    println!("    shared with the app's Settings → Integrations.\n");
    println!("TRELLO (issue tracking):");
    println!("    connects independently of any repo (no origin needed).");
    println!("    `gud trello connect <token> --key <api-key>` — the key");
    println!("    comes from https://trello.com/app-key (public by");
    println!("    Trello's own docs); the token from the authorize page.");
    println!("    Boards are the scope (`gud trello boards`), a card's");
    println!("    list is its status. Tokens are shared with the app's");
    println!("    Settings → Integrations.\n");
    println!("OPTIONS:");
    println!("    --path <p>      repo path (same as positional target)");
    println!("    --uri <uri>     gitgud:// repo URI");
    println!("    --json          machine-readable JSON on stdout (GUD_OUTPUT=json)");
    println!("    --no-color      disable ANSI colors even on a TTY");
    println!("    --hidden        headless/automation mode");
    println!("    -V, --version   print version");
    println!("    -h, --help      print this help");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn positional_target() {
        let p = parse_args(&s(&["C:/dev/myrepo"])).unwrap();
        assert_eq!(p.command, Command::Open);
        assert_eq!(p.target.as_deref(), Some("C:/dev/myrepo"));
        assert!(!p.hidden);
    }

    #[test]
    fn status_subcommand() {
        let p = parse_args(&s(&["status"])).unwrap();
        assert_eq!(p.command, Command::Status);
        assert_eq!(p.target, None);
    }

    #[test]
    fn open_subcommand_with_target() {
        let p = parse_args(&s(&["open", "myrepo"])).unwrap();
        assert_eq!(p.command, Command::Open);
        assert_eq!(p.target.as_deref(), Some("myrepo"));
    }

    #[test]
    fn path_flag() {
        let p = parse_args(&s(&["--path", "C:/x"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("C:/x"));
    }

    #[test]
    fn uri_flag_decodes() {
        let p = parse_args(&s(&["--uri", "gitgud://repo/C%3A%2Fdev%2Fmyrepo"])).unwrap();
        let target = p.target.unwrap().replace('/', "\\");
        #[cfg(windows)]
        assert_eq!(target, "C:\\dev\\myrepo");
    }

    #[test]
    fn hidden_combines() {
        let p = parse_args(&s(&["--hidden", "myrepo"])).unwrap();
        assert!(p.hidden);
        assert_eq!(p.target.as_deref(), Some("myrepo"));
    }

    #[test]
    fn unknown_flag_errors() {
        assert!(parse_args(&s(&["--bogus"])).is_err());
    }

    #[test]
    fn two_positionals_error() {
        assert!(parse_args(&s(&["a", "b"])).is_err());
    }

    #[test]
    fn path_flag_missing_value_errors() {
        assert!(parse_args(&s(&["--path"])).is_err());
    }

    #[test]
    fn uri_percent_decoding() {
        assert_eq!(percent_decode("C%3A%2Fx"), "C:/x");
        assert_eq!(percent_decode("plain"), "plain");
        assert_eq!(percent_decode("100%"), "100%"); // trailing, undecodable
    }

    #[test]
    fn graph_subcommand_with_target_and_flags() {
        let p = parse_args(&s(&["graph", "myrepo", "-n", "50", "--gitgud", "--no-color"])).unwrap();
        assert_eq!(p.command, Command::Graph);
        assert_eq!(p.target.as_deref(), Some("myrepo"));
        assert_eq!(p.limit, Some(50));
        assert!(p.open_in_app);
        assert!(p.no_color);
    }

    #[test]
    fn setup_and_version_subcommands() {
        assert_eq!(parse_args(&s(&["setup"])).unwrap().command, Command::Setup);
        assert_eq!(parse_args(&s(&["version"])).unwrap().command, Command::Version);
    }

    #[test]
    fn json_flag_and_limit_errors() {
        let p = parse_args(&s(&["--json", "status"])).unwrap();
        assert!(p.json);
        assert_eq!(p.command, Command::Status);
        assert!(parse_args(&s(&["--limit", "x"])).is_err());
        assert!(parse_args(&s(&["-n"])).is_err());
    }

    // ---- Phase 5d: pr/issue/github two-level parsing ----

    #[test]
    fn pr_list_subcommand() {
        let p = parse_args(&s(&["pr", "list"])).unwrap();
        assert_eq!(p.command, Command::Pr);
        assert_eq!(p.sub.as_deref(), Some("list"));
        let p = parse_args(&s(&["pr", "list", "--state", "merged", "-n", "10"])).unwrap();
        assert_eq!(p.state.as_deref(), Some("merged"));
        assert_eq!(p.limit, Some(10));
    }

    #[test]
    fn pr_view_takes_number_then_target() {
        let p = parse_args(&s(&["pr", "view", "42", "myrepo"])).unwrap();
        assert_eq!(p.number, Some(42));
        assert_eq!(p.target.as_deref(), Some("myrepo"));
    }

    #[test]
    fn pr_merge_method_and_comment_message() {
        let p = parse_args(&s(&["pr", "merge", "7", "--method", "squash"])).unwrap();
        assert_eq!(p.method.as_deref(), Some("squash"));
        let p = parse_args(&s(&["pr", "comment", "3", "-m", "lgtm"])).unwrap();
        assert_eq!(p.message.as_deref(), Some("lgtm"));
    }

    #[test]
    fn issue_and_github_subs() {
        let p = parse_args(&s(&["issue", "list", "--state", "closed"])).unwrap();
        assert_eq!(p.command, Command::Issue);
        assert_eq!(p.sub.as_deref(), Some("list"));
        let p = parse_args(&s(&["github", "connect", "tok123"])).unwrap();
        assert_eq!(p.command, Command::Github);
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("tok123"));
        assert_eq!(parse_args(&s(&["github", "status"])).unwrap().sub.as_deref(), Some("status"));
    }

    #[test]
    fn github_connect_stdin_dash_is_positional() {
        let p = parse_args(&s(&["github", "connect", "-"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("-"));
    }

    // ---- Phase 5l: gitlab account-level command ----

    #[test]
    fn gitlab_subs() {
        let p = parse_args(&s(&["gitlab", "status"])).unwrap();
        assert_eq!(p.command, Command::Gitlab);
        assert_eq!(p.sub.as_deref(), Some("status"));
        let p = parse_args(&s(&["gitlab", "connect", "glpat-tok"])).unwrap();
        assert_eq!(p.command, Command::Gitlab);
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("glpat-tok"));
        let p = parse_args(&s(&["gitlab", "disconnect"])).unwrap();
        assert_eq!(p.command, Command::Gitlab);
        assert_eq!(p.sub.as_deref(), Some("disconnect"));
        // `-` is the stdin marker, same as `github connect -`.
        let p = parse_args(&s(&["gitlab", "connect", "-"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("-"));
    }

    #[test]
    fn gitlab_validation_errors() {
        assert!(parse_args(&s(&["gitlab"])).is_err()); // no sub
        let e = parse_args(&s(&["gitlab", "view"])).unwrap_err();
        assert!(e.contains("unknown `gitlab` subcommand"), "{e}");
        // Same lenience as `github`: platform flags are accepted but
        // ignored by account-level subs (the `_`-arm leak check only
        // guards non-platform commands).
        assert!(parse_args(&s(&["gitlab", "status", "--method", "squash"])).is_ok());
    }

    // ---- Phase 6h: bitbucket account-level command ----

    #[test]
    fn bitbucket_subs() {
        let p = parse_args(&s(&["bitbucket", "status"])).unwrap();
        assert_eq!(p.command, Command::Bitbucket);
        assert_eq!(p.sub.as_deref(), Some("status"));
        let p = parse_args(&s(&["bitbucket", "connect", "app-pass"])).unwrap();
        assert_eq!(p.command, Command::Bitbucket);
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("app-pass"));
        let p = parse_args(&s(&["bitbucket", "disconnect"])).unwrap();
        assert_eq!(p.command, Command::Bitbucket);
        assert_eq!(p.sub.as_deref(), Some("disconnect"));
        // `-` is the stdin marker, same as the other providers.
        let p = parse_args(&s(&["bitbucket", "connect", "-"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("-"));
    }

    #[test]
    fn bitbucket_validation_errors() {
        assert!(parse_args(&s(&["bitbucket"])).is_err()); // no sub
                                                          // No `login` — OAuth is deferred.
        let e = parse_args(&s(&["bitbucket", "login"])).unwrap_err();
        assert!(e.contains("unknown `bitbucket` subcommand"), "{e}");
        // OAuth/server flags get actionable pointers.
        let e = parse_args(&s(&["bitbucket", "connect", "tok", "--client-id", "x"])).unwrap_err();
        assert!(e.contains("app password"), "{e}");
        let e = parse_args(&s(&["bitbucket", "connect", "tok", "--server-url", "x"])).unwrap_err();
        assert!(e.contains("cloud-only"), "{e}");
    }

    // ---- Phase 6i: azure account-level command ----

    #[test]
    fn azure_subs() {
        let p = parse_args(&s(&["azure", "status"])).unwrap();
        assert_eq!(p.command, Command::Azure);
        assert_eq!(p.sub.as_deref(), Some("status"));
        let p = parse_args(&s(&["azure", "connect", "pat-token", "--org", "contoso"])).unwrap();
        assert_eq!(p.command, Command::Azure);
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("pat-token"));
        assert_eq!(p.org.as_deref(), Some("contoso"));
        let p = parse_args(&s(&["azure", "disconnect"])).unwrap();
        assert_eq!(p.command, Command::Azure);
        assert_eq!(p.sub.as_deref(), Some("disconnect"));
        // `-` is the stdin marker, same as the other providers.
        let p = parse_args(&s(&["azure", "connect", "-", "--org", "contoso"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("-"));
    }

    #[test]
    fn azure_validation_errors() {
        let e = parse_args(&s(&["azure", "connect", "tok"])).unwrap_err();
        assert!(e.contains("--org"), "{e}");
        assert!(parse_args(&s(&["azure", "status", "--org", "x"])).is_err());
        assert!(parse_args(&s(&["azure"])).is_err()); // no sub
                                                      // No `login` — OAuth is deferred.
        let e = parse_args(&s(&["azure", "login"])).unwrap_err();
        assert!(e.contains("unknown `azure` subcommand"), "{e}");
        // OAuth/server flags get actionable pointers.
        let e = parse_args(&s(&["azure", "connect", "tok", "--client-id", "x"])).unwrap_err();
        assert!(e.contains("personal access tokens"), "{e}");
        let e = parse_args(&s(&["azure", "connect", "tok", "--server-url", "x"])).unwrap_err();
        assert!(e.contains("cloud-only"), "{e}");
    }

    #[test]
    fn codeberg_command() {
        let p = parse_args(&s(&["codeberg", "connect", "-"])).unwrap();
        assert_eq!(
            (p.command, p.sub.as_deref(), p.target.as_deref()),
            (Command::Codeberg, Some("connect"), Some("-"))
        );
        for bad in
            [&["codeberg"][..], &["codeberg", "login"], &["codeberg", "connect", "t", "--server-url", "x"]]
        {
            assert!(parse_args(&s(bad)).is_err(), "{bad:?}");
        }
    }

    // ---- Phase 6j: jira issue-tracker command ----

    #[test]
    fn jira_subs() {
        let p = parse_args(&s(&["jira", "status"])).unwrap();
        assert_eq!(p.command, Command::Jira);
        assert_eq!(p.sub.as_deref(), Some("status"));

        // Cloud connect: token + --url + --email.
        let p = parse_args(&s(&[
            "jira",
            "connect",
            "tok",
            "--url",
            "https://acme.atlassian.net",
            "--email",
            "mia@acme.example",
        ]))
        .unwrap();
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("tok"));
        assert_eq!(p.url.as_deref(), Some("https://acme.atlassian.net"));
        assert_eq!(p.email.as_deref(), Some("mia@acme.example"));

        // Server/DC connect needs no email; `-` is the stdin marker.
        let p = parse_args(&s(&["jira", "connect", "-", "--url", "https://jira.corp.example"])).unwrap();
        assert_eq!(p.target.as_deref(), Some("-"));
        assert_eq!(p.email, None);

        // list filters.
        let p = parse_args(&s(&[
            "jira",
            "list",
            "--all",
            "--state",
            "closed",
            "--project",
            "GUD",
            "--text",
            "crash",
            "-n",
            "25",
        ]))
        .unwrap();
        assert_eq!(p.sub.as_deref(), Some("list"));
        assert!(p.all);
        assert_eq!(p.state.as_deref(), Some("closed"));
        assert_eq!(p.project.as_deref(), Some("GUD"));
        assert_eq!(p.text.as_deref(), Some("crash"));
        assert_eq!(p.limit, Some(25));

        // Key-taking subs.
        let p = parse_args(&s(&["jira", "view", "GUD-123"])).unwrap();
        assert_eq!(p.sub.as_deref(), Some("view"));
        assert_eq!(p.issue_key.as_deref(), Some("GUD-123"));
        let p = parse_args(&s(&["jira", "transitions", "GUD-123"])).unwrap();
        assert_eq!(p.issue_key.as_deref(), Some("GUD-123"));
        let p = parse_args(&s(&["jira", "transition", "GUD-123", "31"])).unwrap();
        assert_eq!(p.issue_key.as_deref(), Some("GUD-123"));
        assert_eq!(p.target_id.as_deref(), Some("31"));

        // comment: key first, then the body words.
        let p = parse_args(&s(&["jira", "comment", "GUD-123", "looks", "good", "to", "me"])).unwrap();
        assert_eq!(p.sub.as_deref(), Some("comment"));
        assert_eq!(p.issue_key.as_deref(), Some("GUD-123"));
        assert_eq!(p.body_words.join(" "), "looks good to me");

        let p = parse_args(&s(&["jira", "disconnect"])).unwrap();
        assert_eq!(p.command, Command::Jira);
        assert_eq!(p.sub.as_deref(), Some("disconnect"));
    }

    #[test]
    fn jira_validation_errors() {
        assert!(parse_args(&s(&["jira"])).is_err()); // no sub
        let e = parse_args(&s(&["jira", "frobnicate"])).unwrap_err();
        assert!(e.contains("unknown `jira` subcommand"), "{e}");

        // No `login` — OAuth 3LO is deferred.
        let e = parse_args(&s(&["jira", "login"])).unwrap_err();
        assert!(e.contains("unknown `jira` subcommand"), "{e}");

        // connect needs --url.
        let e = parse_args(&s(&["jira", "connect", "tok"])).unwrap_err();
        assert!(e.contains("--url"), "{e}");
        // Cloud site needs --email (checked before the request).
        let e =
            parse_args(&s(&["jira", "connect", "tok", "--url", "https://acme.atlassian.net"])).unwrap_err();
        assert!(e.contains("--email"), "{e}");
        // Server site: no email needed.
        parse_args(&s(&["jira", "connect", "tok", "--url", "https://jira.corp.example"])).unwrap();

        // Key-taking subs need their key.
        let e = parse_args(&s(&["jira", "view"])).unwrap_err();
        assert!(e.contains("issue key"), "{e}");
        let e = parse_args(&s(&["jira", "transitions"])).unwrap_err();
        assert!(e.contains("issue key"), "{e}");
        // transition needs key AND id.
        let e = parse_args(&s(&["jira", "transition", "GUD-1"])).unwrap_err();
        assert!(e.contains("transition id"), "{e}");
        // comment needs a body.
        let e = parse_args(&s(&["jira", "comment", "GUD-1"])).unwrap_err();
        assert!(e.contains("body"), "{e}");

        // Bad --state value.
        let e = parse_args(&s(&["jira", "list", "--state", "done"])).unwrap_err();
        assert!(e.contains("open, closed or all"), "{e}");

        // Flag scope.
        let e = parse_args(&s(&["jira", "status", "--url", "x"])).unwrap_err();
        assert!(e.contains("--url is only valid"), "{e}");
        let e = parse_args(&s(&["jira", "view", "GUD-1", "--state", "open"])).unwrap_err();
        assert!(e.contains("--state is only valid"), "{e}");
        let e = parse_args(&s(&["jira", "comment", "GUD-1", "hi", "-m", "x"])).unwrap_err();
        assert!(e.contains("pr comment"), "{e}");
        // OAuth/server flags get actionable pointers.
        let e = parse_args(&s(&[
            "jira",
            "connect",
            "tok",
            "--url",
            "https://x.corp.example",
            "--client-id",
            "abc",
        ]))
        .unwrap_err();
        assert!(e.contains("--client-id"), "{e}");
        let e = parse_args(&s(&[
            "jira",
            "connect",
            "tok",
            "--url",
            "https://x.corp.example",
            "--server-url",
            "x",
        ]))
        .unwrap_err();
        assert!(e.contains("--server-url"), "{e}");
    }

    // ---- Phase 5m: github/gitlab login (OAuth PKCE) ----

    #[test]
    fn login_subs_parse() {
        let p = parse_args(&s(&["github", "login"])).unwrap();
        assert_eq!(p.command, Command::Github);
        assert_eq!(p.sub.as_deref(), Some("login"));
        assert_eq!(p.client_id, None);
        let p = parse_args(&s(&["gitlab", "login", "--client-id", "abc"])).unwrap();
        assert_eq!(p.command, Command::Gitlab);
        assert_eq!(p.sub.as_deref(), Some("login"));
        assert_eq!(p.client_id.as_deref(), Some("abc"));
    }

    #[test]
    fn login_validation_errors() {
        // --client-id is login-only (both providers + non-platform cmds).
        assert!(parse_args(&s(&["github", "connect", "tok", "--client-id", "x"])).is_err());
        assert!(parse_args(&s(&["gitlab", "status", "--client-id", "x"])).is_err());
        assert!(parse_args(&s(&["graph", "--client-id", "x"])).is_err());
        // login takes no positional (the client ID comes from the flag).
        assert!(parse_args(&s(&["github", "login", "extra"])).is_err());
        // --client-id without a value.
        assert!(parse_args(&s(&["github", "login", "--client-id"])).is_err());
    }

    // ---- Phase 5n: github/gitlab connect --server-url ----

    #[test]
    fn server_url_parses_and_is_connect_only() {
        let p = parse_args(&s(&["github", "connect", "tok", "--server-url", "https://git.corp.example"]))
            .unwrap();
        assert_eq!(p.command, Command::Github);
        assert_eq!(p.sub.as_deref(), Some("connect"));
        assert_eq!(p.target.as_deref(), Some("tok"));
        assert_eq!(p.server_url.as_deref(), Some("https://git.corp.example"));
        let p = parse_args(&s(&["gitlab", "connect", "-", "--server-url", "https://gl.internal"])).unwrap();
        assert_eq!(p.server_url.as_deref(), Some("https://gl.internal"));
        // Wrong subs / commands (both providers + non-platform).
        assert!(parse_args(&s(&["github", "login", "--server-url", "x"])).is_err());
        assert!(parse_args(&s(&["gitlab", "status", "--server-url", "x"])).is_err());
        assert!(parse_args(&s(&["github", "disconnect", "--server-url", "x"])).is_err());
        assert!(parse_args(&s(&["graph", "--server-url", "x"])).is_err());
        // Missing value.
        assert!(parse_args(&s(&["github", "connect", "tok", "--server-url"])).is_err());
        // --client-id stays login-only even next to --server-url.
        assert!(
            parse_args(&s(&["github", "connect", "tok", "--server-url", "x", "--client-id", "y"])).is_err()
        );
    }

    #[test]
    fn subcommand_validation_errors() {
        assert!(parse_args(&s(&["pr"])).is_err()); // no sub
        assert!(parse_args(&s(&["pr", "bogus"])).is_err()); // unknown sub
        assert!(parse_args(&s(&["pr", "view"])).is_err()); // no number
        assert!(parse_args(&s(&["pr", "view", "x"])).is_err()); // non-numeric number
        assert!(parse_args(&s(&["pr", "comment", "1"])).is_err()); // no -m
        assert!(parse_args(&s(&["issue", "connect"])).is_err());
        assert!(parse_args(&s(&["github", "view"])).is_err());
        assert!(parse_args(&s(&["pr", "merge", "1", "--method", "bogus"])).is_err());
        assert!(parse_args(&s(&["pr", "list", "--state", "bogus"])).is_err());
        assert!(parse_args(&s(&["pr", "list", "--method", "merge"])).is_err()); // method only for merge
        assert!(parse_args(&s(&["graph", "--state", "open"])).is_err()); // flag leak
    }

    // ---- Phase 5j: completion ----

    #[test]
    fn completion_routes_and_validates() {
        let p = parse_args(&s(&["completion", "zsh"])).unwrap();
        assert_eq!(p.command, Command::Completion);
        assert_eq!(p.sub.as_deref(), Some("zsh"));
        for sh in ["bash", "zsh", "fish", "powershell"] {
            assert!(parse_args(&s(&["completion", sh])).is_ok(), "{sh} must parse");
        }
        assert!(parse_args(&s(&["completion"])).is_err()); // no shell
        assert!(parse_args(&s(&["completion", "tcsh"])).is_err()); // unknown shell
    }
}
