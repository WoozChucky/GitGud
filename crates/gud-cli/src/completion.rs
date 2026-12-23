//! `gud completion` — shell completion scripts (Phase 5 part 5j).
//!
//! The clap model below mirrors the hand-rolled parser in `args.rs` and is
//! used ONLY to generate completion scripts; parsing stays hand-rolled
//! (clap was accepted for this purpose only). Drift-guard tests at the bottom
//! keep the two surfaces in sync in both directions.

use clap::builder::PossibleValuesParser;
use clap::{Arg, ArgAction, Command};
use clap_complete::{generate, Shell};

use crate::args::ParsedArgs;

/// An account command that only takes a token (no browser sign-in).
fn token_only(name: &'static str, about: &'static str, also: Option<Arg>) -> Command {
    Command::new(name)
        .about(about)
        .subcommand(Command::new("status").about("print connection status"))
        .subcommand(
            Command::new("connect")
                .about("store a token (`-` reads the first stdin line)")
                .arg(
                    Arg::new("token")
                        .value_name("TOKEN|-")
                        .required(true)
                        .help("token, or `-` to read it from stdin"),
                )
                .args(also),
        )
        .subcommand(Command::new("disconnect").about("remove the stored token"))
}

/// The clap mirror of the `gud` CLI surface (completion source only).
pub fn gud_command() -> Command {
    Command::new("gud")
        .about("GitGud CLI — open repos, status, commit graph, GitHub/GitLab platform commands")
        .version(env!("CARGO_PKG_VERSION"))
        // Global flags: the hand-rolled parser accepts these anywhere.
        .arg(flag("json", "machine-readable JSON on stdout (GUD_OUTPUT=json)").global(true))
        .arg(flag("no-color", "disable ANSI colors even on a TTY").global(true))
        .arg(flag("hidden", "headless/automation mode").global(true))
        .arg(opt("path", "P", "repo path (same as positional target)").global(true))
        .arg(opt("uri", "URI", "gitgud:// repo URI").global(true))
        .subcommand(
            Command::new("open").about("open a repo in the running GitGud app (default)").arg(target()),
        )
        .subcommand(Command::new("status").about("print repo status (works without the app)").arg(target()))
        .subcommand(
            Command::new("graph")
                .about("print the commit graph in the terminal")
                .arg(target())
                .arg(limit())
                .arg(flag("gitgud", "open in GitGud Desktop instead of the terminal")),
        )
        .subcommand(Command::new("setup").about("print local system configuration"))
        .subcommand(Command::new("version").about("print the version number"))
        .subcommand(
            Command::new("pr")
                .about("pull requests (GitHub/GitLab)")
                .subcommand(
                    Command::new("list")
                        .about("list pull requests")
                        .arg(target())
                        .arg(state(&["open", "merged", "closed"], "open|merged|closed"))
                        .arg(limit()),
                )
                .subcommand(
                    Command::new("view")
                        .about("show a pull request with its comments")
                        .arg(number())
                        .arg(target()),
                )
                .subcommand(
                    Command::new("comment")
                        .about("comment on a pull request")
                        .arg(number())
                        .arg(target())
                        .arg(opt("message", "BODY", "comment body").short('m')),
                )
                .subcommand(
                    Command::new("merge").about("merge a pull request").arg(number()).arg(target()).arg(
                        opt("method", "METHOD", "merge|squash|rebase")
                            .value_parser(["merge", "squash", "rebase"]),
                    ),
                ),
        )
        .subcommand(
            Command::new("issue").about("issues (GitHub/GitLab)").subcommand(
                Command::new("list")
                    .about("list issues")
                    .arg(target())
                    .arg(state(&["open", "closed"], "open|closed"))
                    .arg(limit()),
            ),
        )
        .subcommand(
            Command::new("github")
                .about("GitHub connection (account-level, no repo needed)")
                .subcommand(Command::new("status").about("print connection status"))
                .subcommand(
                    Command::new("connect")
                        .about("store a GitHub PAT (`-` reads the first stdin line)")
                        .arg(
                            Arg::new("token")
                                .value_name("TOKEN|-")
                                .required(true)
                                .help("PAT, or `-` to read it from stdin"),
                        )
                        .arg(opt(
                            "server-url",
                            "URL",
                            "self-hosted server root URL (persisted; GitHub Enterprise / self-hosted GitLab)",
                        )),
                )
                .subcommand(Command::new("login").about("browser sign-in via OAuth (PKCE)").arg(opt(
                    "client-id",
                    "ID",
                    "OAuth app client ID (stored for next time)",
                )))
                .subcommand(Command::new("disconnect").about("remove the stored PAT")),
        )
        .subcommand(
            Command::new("gitlab")
                .about("GitLab connection (account-level, no repo needed)")
                .subcommand(Command::new("status").about("print connection status"))
                .subcommand(
                    Command::new("connect")
                        .about("store a GitLab PAT (`-` reads the first stdin line)")
                        .arg(
                            Arg::new("token")
                                .value_name("TOKEN|-")
                                .required(true)
                                .help("PAT, or `-` to read it from stdin"),
                        )
                        .arg(opt(
                            "server-url",
                            "URL",
                            "self-hosted server root URL (persisted; GitHub Enterprise / self-hosted GitLab)",
                        )),
                )
                .subcommand(Command::new("login").about("browser sign-in via OAuth (PKCE)").arg(opt(
                    "client-id",
                    "ID",
                    "OAuth app client ID (stored for next time)",
                )))
                .subcommand(Command::new("disconnect").about("remove the stored PAT")),
        )
        .subcommand(token_only("bitbucket", "Bitbucket connection (app password)", None))
        .subcommand(token_only(
            "azure",
            "Azure DevOps connection (personal access token)",
            Some(opt("org", "NAME", "organization the token was made for")),
        ))
        .subcommand(token_only("codeberg", "Codeberg connection (access token)", None))
        .subcommand(
            Command::new("jira")
                .about("Jira issue tracking (account-level, no repo needed)")
                .subcommand(Command::new("status").about("print connection status"))
                .subcommand(
                    Command::new("connect")
                        .about("store a Jira API token / PAT (`-` reads the first stdin line)")
                        .arg(
                            Arg::new("token")
                                .value_name("TOKEN|-")
                                .required(true)
                                .help("API token (Cloud) or PAT (Server), or `-` to read it from stdin"),
                        )
                        .arg(opt(
                            "url",
                            "URL",
                            "Jira site root (https://acme.atlassian.net or https://jira.corp.example)",
                        ))
                        .arg(opt(
                            "email",
                            "EMAIL",
                            "Jira Cloud account email (required for *.atlassian.net sites)",
                        )),
                )
                .subcommand(Command::new("disconnect").about("remove the stored token"))
                .subcommand(
                    Command::new("list")
                        .about("list issues (default scope: mine + open)")
                        .arg(flag("all", "do not limit to issues assigned to me"))
                        .arg(state(&["open", "closed", "all"], "open|closed|all"))
                        .arg(opt("project", "KEY", "project key filter"))
                        .arg(opt("text", "TEXT", "summary text filter"))
                        .arg(limit()),
                )
                .subcommand(Command::new("view").about("show an issue with its transitions").arg(issue_key()))
                .subcommand(
                    Command::new("transitions").about("list an issue's status transitions").arg(issue_key()),
                )
                .subcommand(
                    Command::new("transition")
                        .about("move an issue to a transition's target state")
                        .arg(issue_key())
                        .arg(
                            Arg::new("id")
                                .value_name("ID")
                                .required(true)
                                .help("transition id (`gud jira transitions <KEY>` lists them)"),
                        ),
                )
                .subcommand(
                    Command::new("comment").about("comment on an issue").arg(issue_key()).arg(
                        Arg::new("body")
                            .value_name("BODY...")
                            .required(true)
                            .help("comment body (the words after the issue key)"),
                    ),
                ),
        )
        .subcommand(
            Command::new("trello")
                .about("Trello issue tracking (account-level, no repo needed)")
                .subcommand(Command::new("status").about("print connection status"))
                .subcommand(
                    Command::new("connect")
                        .about("store a Trello user token (`-` reads the first stdin line)")
                        .arg(
                            Arg::new("token")
                                .value_name("TOKEN|-")
                                .required(true)
                                .help("user token from the authorize page, or `-` to read it from stdin"),
                        )
                        .arg(opt(
                            "key",
                            "KEY",
                            "API key from https://trello.com/app-key (defaults to the stored one)",
                        )),
                )
                .subcommand(Command::new("disconnect").about("remove the stored token and API key"))
                .subcommand(Command::new("boards").about("list the member's open boards"))
                .subcommand(
                    Command::new("list")
                        .about("list cards on a board (default scope: open)")
                        .arg(opt("board", "ID", "board id (`gud trello boards` lists them)"))
                        .arg(state(&["open", "closed", "all"], "open|closed|all"))
                        .arg(opt("text", "TEXT", "card name/description text filter"))
                        .arg(limit()),
                )
                .subcommand(Command::new("view").about("show a card with its available lists").arg(card_id()))
                .subcommand(
                    Command::new("lists").about("list the board's lists a card can move to").arg(card_id()),
                )
                .subcommand(
                    Command::new("move").about("move a card to another list").arg(card_id()).arg(
                        Arg::new("list")
                            .value_name("LIST")
                            .required(true)
                            .help("list id (`gud trello lists <CARD>` lists them)"),
                    ),
                )
                .subcommand(Command::new("comments").about("list a card's comments").arg(card_id()))
                .subcommand(
                    Command::new("comment").about("comment on a card").arg(card_id()).arg(
                        Arg::new("body")
                            .value_name("BODY...")
                            .required(true)
                            .help("comment body (the words after the card id)"),
                    ),
                ),
        )
        .subcommand(
            Command::new("completion").about("print a shell completion script").arg(
                Arg::new("shell")
                    .value_name("SHELL")
                    .required(true)
                    .value_parser(["bash", "zsh", "fish", "powershell"])
                    .help("bash, zsh, fish or powershell"),
            ),
        )
}

fn flag(long: &'static str, help: &'static str) -> Arg {
    Arg::new(long).long(long).action(ArgAction::SetTrue).help(help)
}

fn opt(long: &'static str, value_name: &'static str, help: &'static str) -> Arg {
    Arg::new(long).long(long).value_name(value_name).help(help)
}

/// `--state` with its allowed values (completion suggests them; the
/// hand-rolled parser validates at runtime).
fn state(values: &'static [&'static str], help: &'static str) -> Arg {
    opt("state", "STATE", help).value_parser(PossibleValuesParser::new(values))
}

/// `-n/--limit` row cap (graph + list commands).
fn limit() -> Arg {
    opt("limit", "N", "max rows (default 100; 0 = all)").short('n')
}

/// Positional repo target.
fn target() -> Arg {
    Arg::new("target").value_name("PATH").help("repo path (searches upward from here)")
}

/// Positional PR number (`pr view|comment|merge`).
fn number() -> Arg {
    Arg::new("number").value_name("NUMBER").required(true).help("pull-request number")
}

/// Positional issue key (`jira view|transitions|transition|comment`;
/// Jira keys are strings like GUD-123).
fn issue_key() -> Arg {
    Arg::new("key").value_name("KEY").required(true).help("issue key (e.g. GUD-123)")
}

/// Positional card id (`trello view|lists|move|comments|comment`;
/// Trello ids are 24-char hex strings).
fn card_id() -> Arg {
    Arg::new("card")
        .value_name("CARD")
        .required(true)
        .help("card id (`gud trello list --board <id>` shows them)")
}

/// `gud completion <shell>` — script to stdout (Cobra convention).
pub fn cmd_completion(parsed: &ParsedArgs) -> i32 {
    let shell = match parsed.sub.as_deref() {
        Some("bash") => Shell::Bash,
        Some("zsh") => Shell::Zsh,
        Some("fish") => Shell::Fish,
        Some("powershell") => Shell::PowerShell,
        _ => unreachable!("shell validated in args.rs"),
    };
    let mut cmd = gud_command();
    generate(shell, &mut cmd, env!("CARGO_BIN_NAME"), &mut std::io::stdout());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn bash_script() -> String {
        let mut cmd = gud_command();
        let mut out: Vec<u8> = Vec::new();
        generate(Shell::Bash, &mut cmd, "gud", &mut out);
        String::from_utf8(out).expect("bash script is UTF-8")
    }

    /// Drift guard (clap → parser): every command/subcommand the clap model
    /// declares must also parse in the hand-rolled parser.
    #[test]
    fn clap_commands_parse_in_hand_rolled_parser() {
        let cmd = gud_command();
        let top: Vec<_> = cmd.get_subcommands().collect();
        let names: Vec<&str> = top.iter().map(|c| c.get_name()).collect();
        assert_eq!(
            names,
            [
                "open",
                "status",
                "graph",
                "setup",
                "version",
                "pr",
                "issue",
                "github",
                "gitlab",
                "bitbucket",
                "azure",
                "codeberg",
                "jira",
                "trello",
                "completion"
            ]
        );
        // Nested subs: pr list|view|comment|merge, issue list, github
        // status|connect|login|disconnect, gitlab status|connect|login|
        // disconnect, jira, trello, completion
        // <shell>.
        for (parent, expected) in [
            ("pr", vec!["list", "view", "comment", "merge"]),
            ("issue", vec!["list"]),
            ("github", vec!["status", "connect", "login", "disconnect"]),
            ("gitlab", vec!["status", "connect", "login", "disconnect"]),
            ("bitbucket", vec!["status", "connect", "disconnect"]),
            ("azure", vec!["status", "connect", "disconnect"]),
            ("codeberg", vec!["status", "connect", "disconnect"]),
            (
                "jira",
                vec![
                    "status",
                    "connect",
                    "disconnect",
                    "list",
                    "view",
                    "transitions",
                    "transition",
                    "comment",
                ],
            ),
            (
                "trello",
                vec![
                    "status",
                    "connect",
                    "disconnect",
                    "boards",
                    "list",
                    "view",
                    "lists",
                    "move",
                    "comments",
                    "comment",
                ],
            ),
            ("completion", vec![]),
        ] {
            let p = top.iter().find(|c| c.get_name() == parent).unwrap();
            let subs: Vec<&str> = p.get_subcommands().map(|c| c.get_name()).collect();
            assert_eq!(subs, expected, "`{parent}` subcommands drifted");
        }
        // And the parser accepts every one of them (minimal argv, dummies
        // for required positionals).
        for argv in [
            vec!["open"],
            vec!["status"],
            vec!["graph"],
            vec!["setup"],
            vec!["version"],
            vec!["pr", "list"],
            vec!["pr", "view", "1"],
            vec!["pr", "comment", "1", "-m", "x"],
            vec!["pr", "merge", "1"],
            vec!["issue", "list"],
            vec!["github", "status"],
            vec!["github", "connect", "tok"],
            vec!["github", "login"],
            vec!["github", "disconnect"],
            vec!["gitlab", "status"],
            vec!["gitlab", "connect", "tok"],
            vec!["gitlab", "login"],
            vec!["gitlab", "disconnect"],
            vec!["bitbucket", "connect", "tok"],
            vec!["azure", "connect", "tok", "--org", "contoso"],
            vec!["codeberg", "connect", "tok"],
            vec!["jira", "status"],
            vec![
                "jira",
                "connect",
                "tok",
                "--url",
                "https://acme.atlassian.net",
                "--email",
                "mia@acme.example",
            ],
            vec!["jira", "disconnect"],
            vec!["jira", "list"],
            vec!["jira", "view", "GUD-1"],
            vec!["jira", "transitions", "GUD-1"],
            vec!["jira", "transition", "GUD-1", "31"],
            vec!["jira", "comment", "GUD-1", "hello", "world"],
            vec!["trello", "status"],
            vec!["trello", "connect", "tok", "--key", "apiKEY"],
            vec!["trello", "disconnect"],
            vec!["trello", "boards"],
            vec!["trello", "list", "--board", "boardID"],
            vec!["trello", "view", "cardID"],
            vec!["trello", "lists", "cardID"],
            vec!["trello", "move", "cardID", "listID"],
            vec!["trello", "comments", "cardID"],
            vec!["trello", "comment", "cardID", "hello", "world"],
            vec!["completion", "bash"],
        ] {
            crate::args::parse_args(&s(&argv)).unwrap_or_else(|e| panic!("{argv:?} must parse: {e}"));
        }
    }

    /// Collect quoted flag literals from Rust source: exact `"--xxx"` /
    /// `"-x"` tokens only (error-message strings like `"--path requires a
    /// value"` contain spaces and are skipped).
    fn quoted_flag_literals(src: &str) -> (Vec<String>, Vec<String>) {
        // Scan only the parser code, not `#[cfg(test)]` test literals (e.g.
        // the `--bogus` unknown-flag probes).
        let src = src.split("#[cfg(test)]").next().unwrap_or(src);
        let bytes = src.as_bytes();
        let (mut longs, mut shorts) = (Vec::new(), Vec::new());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'"' {
                i += 1;
                continue;
            }
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && bytes[j] != b'"' && bytes[j] != b'\\' && bytes[j] != b'\n' {
                j += 1;
            }
            let lit = &src[start..j];
            if let Some(rest) = lit.strip_prefix("--") {
                if !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                    && !longs.contains(&lit.to_string())
                {
                    longs.push(lit.to_string());
                }
            } else if lit.len() == 2
                && lit.starts_with('-')
                && lit[1..].chars().all(|c| c.is_ascii_lowercase())
                && !shorts.contains(&lit.to_string())
            {
                shorts.push(lit.to_string());
            }
            i = j + 1;
        }
        (longs, shorts)
    }

    /// Drift guard (parser → clap, both directions): every long/short flag
    /// literal in `args.rs` (minus clap's built-ins `--version/--help`/`-V`/
    /// `-h`) must be declared in the clap model — checked via the generated
    /// bash script, which lists every command's long flags.
    #[test]
    fn parser_flags_all_present_in_clap_model() {
        let (longs, shorts) = quoted_flag_literals(include_str!("args.rs"));
        let script = bash_script();
        for f in &longs {
            if f == "--version" || f == "--help" {
                continue; // clap built-ins
            }
            assert!(
                script.contains(f.as_str()),
                "flag {f} parsed by args.rs but missing from the clap model"
            );
        }
        for sh in &shorts {
            if sh == "-V" || sh == "-h" {
                continue; // clap built-ins
            }
            assert!(
                script.contains(sh.as_str()),
                "short flag {sh} parsed by args.rs but missing from the clap model"
            );
        }
        // Sanity: the scan must have found the real set (guards against the
        // scanner itself silently breaking).
        assert!(longs.contains(&"--json".to_string()));
        assert!(longs.contains(&"--limit".to_string()));
        assert!(shorts.contains(&"-n".to_string()));
        assert!(shorts.contains(&"-m".to_string()));
    }

    /// All four shells generate non-empty scripts naming the binary and
    /// representative commands/flags.
    #[test]
    fn generates_all_four_shells() {
        for (shell, name) in [
            (Shell::Bash, "bash"),
            (Shell::Zsh, "zsh"),
            (Shell::Fish, "fish"),
            (Shell::PowerShell, "powershell"),
        ] {
            let mut cmd = gud_command();
            let mut out: Vec<u8> = Vec::new();
            generate(shell, &mut cmd, "gud", &mut out);
            let text = String::from_utf8(out).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(text.len() > 200, "{name} script suspiciously short");
            assert!(text.contains("gud"), "{name} script missing bin name");
            assert!(text.contains("graph"), "{name} script missing `graph`");
            // fish spells long flags as `-l json`, not `--json`.
            assert!(text.contains("json"), "{name} script missing `json` flag");
            if name != "fish" {
                assert!(text.contains("--json"), "{name} script missing `--json`");
            }
        }
    }
}
