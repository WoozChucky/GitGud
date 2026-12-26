//! The vectors of `app/ui/app/links.test.ts`.

use gud_git::RemoteInfo;
use gud_ui_core::links::*;

fn remote(url: &str) -> RemoteInfo {
    RemoteInfo { name: "origin".into(), url: url.into() }
}

#[test]
fn turns_every_git_url_form_into_the_web_address_without_credentials() {
    for url in [
        "git@github.com:o/r.git",
        "ssh://git@github.com/o/r.git",
        "ssh://git@github.com:22/o/r",
        "https://github.com/o/r.git/",
        "https://user:token@github.com/o/r",
        // Not in the web tests: there, the rest of such a password stays.
        "https://user:to@ken@github.com/o/r",
        // Nor this: there, both slashes stay.
        "git@github.com:/o/r.git",
        "  https://github.com/o/r  ",
    ] {
        assert_eq!(web_root(url).as_deref(), Some("https://github.com/o/r"), "{url}");
    }
    for url in ["C:\\repos\\bare", "/srv/git/r.git", "", "https://", "git@github.com", "file:///srv/r"] {
        assert_eq!(web_root(url), None, "{url}");
    }
    assert_eq!(web_root("http://git.corp:8080/o/r").as_deref(), Some("http://git.corp:8080/o/r"));
}

#[test]
fn links_commits_branches_and_pull_requests_per_host() {
    let is = |got: Option<String>, want: &str| assert_eq!(got.as_deref(), Some(want));
    is(commit_url(&remote("git@gitlab.com:o/r.git"), "abc"), "https://gitlab.com/o/r/-/commit/abc");
    is(commit_url(&remote("https://bitbucket.org/o/r"), "abc"), "https://bitbucket.org/o/r/commits/abc");
    is(commit_url(&remote("https://git.corp.example/o/r"), "abc"), "https://git.corp.example/o/r/commit/abc");
    is(branch_url(&remote("git@github.com:o/r.git"), "feat/a b"), "https://github.com/o/r/tree/feat/a%20b");
    is(branch_url(&remote("https://GitHub.com:443/o/r"), "x"), "https://GitHub.com:443/o/r/tree/x");
    is(branch_url(&remote("https://gitlab.com/o/r"), "x"), "https://gitlab.com/o/r/-/tree/x");
    is(branch_url(&remote("https://bitbucket.org/o/r"), "é"), "https://bitbucket.org/o/r/branch/%C3%A9");
    is(branch_url(&remote("https://git.corp.example/o/r"), "x"), "https://git.corp.example/o/r");
    let pull = |url: &str, base, head| pull_request_url(&remote(url), base, head);
    is(
        pull("https://github.com/o/r", Some("main"), "feat/x"),
        "https://github.com/o/r/compare/main...feat%2Fx?expand=1",
    );
    is(pull("https://github.com/o/r", None, "x"), "https://github.com/o/r/compare/x?expand=1");
    is(
        pull("https://gitlab.com/o/r", Some("a"), "b"),
        "https://gitlab.com/o/r/-/merge_requests/new?merge_request%5Bsource_branch%5D=b&merge_request%5Btarget_branch%5D=a",
    );
    is(
        pull("https://bitbucket.org/o/r", Some("a"), "b"),
        "https://bitbucket.org/o/r/pull-requests/new?source=b&dest=a",
    );
    assert_eq!(pull("/srv/r", Some("main"), "x"), None);
}

#[test]
fn splits_remote_refs_at_the_first_slash_only() {
    assert_eq!(split_remote_ref("origin/feat/x", &[]), (Some("origin"), "feat/x"));
    assert_eq!(split_remote_ref("main", &[]), (None, "main"));
    assert_eq!(split_remote_ref("/x", &[]), (None, "/x"));
}

#[test]
fn a_remote_may_have_a_slash_in_its_name() {
    let named = |name: &str| RemoteInfo { name: name.into(), url: String::new() };
    let remotes = [named("team"), named("team/api"), named("origin")];
    assert_eq!(split_remote_ref("team/api/feat/x", &remotes), (Some("team/api"), "feat/x"));
    assert_eq!(split_remote_ref("team/apis", &remotes), (Some("team"), "apis"));
    // A branch that follows a local one, not a remote called "feat".
    assert_eq!(split_remote_ref("feat/x", &remotes), (None, "feat/x"));
}

#[test]
fn finds_the_token_page_of_an_azure_devops_organization() {
    for given in [
        "contoso",
        " contoso/ ",
        "dev.azure.com/contoso",
        "https://ann@dev.azure.com/contoso/p/_git/app",
        "https://contoso.visualstudio.com/p",
        "HTTPS://Dev.Azure.com/contoso",
    ] {
        assert_eq!(azure_tokens(given), "https://dev.azure.com/contoso/_usersSettings/tokens", "{given}");
    }
    for given in ["", "https://dev.azure.com/", "https://github.com/contoso", "two words"] {
        assert!(azure_tokens(given).contains("learn.microsoft.com"), "{given}");
    }
}

#[test]
fn fills_in_the_bug_form_with_what_is_known() {
    let form = |about, problems| {
        let url = bug_report(about, problems);
        url.strip_prefix("https://github.com/WoozChucky/GitGud/issues/new?").unwrap().to_owned()
    };
    assert_eq!(
        form(Some(("0.1.0", "Windows 11 24H2 (26100), Git 2.56.1")), ""),
        "template=bug_report.yml&version=0.1.0&system=Windows+11+24H2+%2826100%29%2C+Git+2.56.1"
    );
    assert_eq!(form(None, ""), "template=bug_report.yml");
    assert_eq!(form(None, "one\ntwo\n"), "template=bug_report.yml&output=one%0Atwo");
    let problems: Vec<String> = (0..400).map(|n| format!("{n} \"é\" went wrong")).collect();
    let long = bug_report(None, &problems.join("\n"));
    assert!(long.len() < 8000, "{}", long.len());
    assert!(long.ends_with("%0A399+%22%C3%A9%22+went+wrong"));
    let (_, first) = long.split_once("output=").unwrap();
    assert!(first.starts_with(|c: char| c.is_ascii_digit()), "a line was cut: {first:.40}");
    // One line that does not fit at all.
    assert_eq!(form(None, &"x".repeat(9000)), "template=bug_report.yml");
}
