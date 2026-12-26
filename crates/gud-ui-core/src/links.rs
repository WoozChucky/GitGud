//! Addresses of web pages, made from the addresses git uses.

use gud_git::RemoteInfo;

/// GitGud's own pages.
pub const PROJECT: &str = "https://github.com/WoozChucky/GitGud";
pub const WEBSITE: &str = "https://woozchucky.github.io/GitGud/";
pub const FEATURE_REQUEST: &str =
    "https://github.com/WoozChucky/GitGud/issues/new?template=feature_request.yml";

/// `origin/feat/x` as `origin` and `feat/x`. A name that starts with none of
/// the remotes is a local one. While they are not loaded, everything before
/// the first slash counts as one.
pub fn split_remote_ref<'a>(name: &'a str, remotes: &[RemoteInfo]) -> (Option<&'a str>, &'a str) {
    let split = if remotes.is_empty() {
        name.split_once('/').filter(|(remote, _)| !remote.is_empty())
    } else {
        // `team` and `team/api` can both be remotes.
        name.match_indices('/')
            .rev()
            .filter_map(|(slash, _)| Some((name.get(..slash)?, name.get(slash + 1..)?)))
            .find(|(remote, _)| remotes.iter().any(|other| other.name == *remote))
    };
    split.map_or((None, name), |(remote, branch)| (Some(remote), branch))
}

fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let start = text.get(..prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then(|| text.get(prefix.len()..)).flatten()
}

fn is_host_or_user(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// The start page of a repository: `git@host:path` and ssh become https.
pub fn web_root(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    for scheme in ["https://", "http://"] {
        let Some(rest) = strip_prefix_ignoring_case(url, scheme) else { continue };
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        // Never copy or open a password. It can contain an @ itself.
        let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
        let typed = url.get(..scheme.len())?;
        return Some(if path.is_empty() {
            format!("{typed}{host}")
        } else {
            format!("{typed}{host}/{path}")
        });
    }
    let (user, rest) = url.strip_prefix("ssh://").unwrap_or(url).split_once('@')?;
    let (host, path) = rest.split_once([':', '/'])?;
    let has_port = rest.get(host.len()..).is_some_and(|rest| rest.starts_with(':'));
    let path = match path.split_once('/') {
        Some((port, path)) if has_port && port.bytes().all(|b| b.is_ascii_digit()) => path,
        _ => path,
    };
    (is_host_or_user(user) && !host.is_empty() && !path.is_empty()).then(|| format!("https://{host}/{path}"))
}

/// The hosts whose pages are known.
enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    Other,
}

fn host_of(root: &str) -> Host {
    let host = root.split('/').nth(2).unwrap_or("");
    let host = host.split_once(':').map_or(host, |(host, _)| host);
    match host.to_ascii_lowercase().as_str() {
        "github.com" => Host::GitHub,
        "gitlab.com" => Host::GitLab,
        "bitbucket.org" => Host::Bitbucket,
        _ => Host::Other,
    }
}

/// Every byte besides letters, digits and `keep` as `%xx`.
fn escaped(text: &str, keep: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        let letter = char::from(byte);
        if letter.is_ascii_alphanumeric() || keep.contains(letter) {
            escaped.push(letter);
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    escaped
}

/// As `encodeURIComponent` has it.
const IN_PART: &str = "-_.!~*'()";

/// Slashes in the names of branches stay readable.
fn branch_path(branch: &str) -> String {
    escaped(branch, "-_.!~*'()/")
}

pub fn commit_url(remote: &RemoteInfo, oid: &str) -> Option<String> {
    let root = web_root(&remote.url)?;
    Some(match host_of(&root) {
        Host::GitLab => format!("{root}/-/commit/{oid}"),
        Host::Bitbucket => format!("{root}/commits/{oid}"),
        Host::GitHub | Host::Other => format!("{root}/commit/{oid}"),
    })
}

/// On a host that is not known, the start page of the repository.
pub fn branch_url(remote: &RemoteInfo, branch: &str) -> Option<String> {
    let root = web_root(&remote.url)?;
    let branch = branch_path(branch);
    Some(match host_of(&root) {
        Host::GitHub => format!("{root}/tree/{branch}"),
        Host::GitLab => format!("{root}/-/tree/{branch}"),
        Host::Bitbucket => format!("{root}/branch/{branch}"),
        Host::Other => root,
    })
}

/// The page that asks to merge `head` into `base`. Without a base the host
/// takes its default branch.
pub fn pull_request_url(remote: &RemoteInfo, base: Option<&str>, head: &str) -> Option<String> {
    let root = web_root(&remote.url)?;
    let from = escaped(head, IN_PART);
    let into = |before: &str, after: &str| {
        base.map_or(String::new(), |base| format!("{before}{}{after}", escaped(base, IN_PART)))
    };
    Some(match host_of(&root) {
        Host::GitHub => format!("{root}/compare/{}{from}?expand=1", into("", "...")),
        Host::GitLab => format!(
            "{root}/-/merge_requests/new?merge_request%5Bsource_branch%5D={from}{}",
            into("&merge_request%5Btarget_branch%5D=", "")
        ),
        Host::Bitbucket => format!("{root}/pull-requests/new?source={from}{}", into("&dest=", "")),
        Host::Other => root,
    })
}

/// Where an organization of Azure DevOps, given by name or address, makes its
/// tokens. While none is given, the page that explains them.
pub fn azure_tokens(organization: &str) -> String {
    let mut rest = organization.trim();
    for scheme in ["https://", "http://"] {
        rest = strip_prefix_ignoring_case(rest, scheme).unwrap_or(rest);
    }
    let first = rest.split('/').next().unwrap_or("");
    rest = first.find('@').and_then(|at| rest.get(at + 1..)).unwrap_or(rest);
    rest = strip_prefix_ignoring_case(rest, "dev.azure.com/").unwrap_or(rest);
    let name = rest.split('/').next().unwrap_or("");
    let hosted = name.split_once('.').filter(|(_, host)| host.eq_ignore_ascii_case("visualstudio.com"));
    let name = hosted.map_or(name, |(name, _)| name);
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
        format!("https://dev.azure.com/{name}/_usersSettings/tokens")
    } else {
        "https://learn.microsoft.com/en-us/azure/devops/organizations/accounts/use-personal-access-tokens-to-authenticate".into()
    }
}

/// GitHub refuses longer addresses.
const ADDRESS: usize = 7000;

/// The form for a bug, filled in with what GitGud knows: its version and the
/// system, and of the problems it noted the latest that fit.
pub fn bug_report(about: Option<(&str, &str)>, problems: &str) -> String {
    let mut problems = problems.trim();
    while escaped(problems, IN_PART).len() > ADDRESS {
        problems = problems.split_once('\n').map_or("", |(_, later)| later);
    }
    let mut url = format!("{PROJECT}/issues/new?template=bug_report.yml");
    let mut add = |name: &str, value: &str| {
        let value = escaped(value, "*-._ ").replace(' ', "+");
        url.push_str(&format!("&{name}={value}"));
    };
    if let Some((version, system)) = about {
        add("version", version);
        add("system", system);
    }
    if !problems.trim().is_empty() {
        add("output", problems);
    }
    url
}
