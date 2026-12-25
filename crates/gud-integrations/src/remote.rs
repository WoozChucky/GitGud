//! Provider detection from git remote URLs (pure — no network).
//!
//! Cloud providers only for detection: a `github.com` origin means the
//! GitHub adapter applies, a `gitlab.com` origin the GitLab adapter
//! (part 5k), a `bitbucket.org` origin the Bitbucket adapter
//! (part 6h — cloud-only; Bitbucket Server is not detected),
//! and a `dev.azure.com` / `*.visualstudio.com` / `ssh.dev.azure.com`
//! origin the Azure DevOps adapter (part 6i — cloud-only;
//! Azure DevOps Server is not detected).
//! Self-hosted hosts (GitHub Enterprise Server,
//! self-hosted GitLab) are NOT auto-detected — part 5n adds
//! [`resolve_hosting`]: a configured server root URL (settings) is
//! matched against the origin's host, and the API base is derived
//! (`{root}/api/v3` / `{root}/api/v4`) for `with_base_url`.

use gud_http::{has_login, ADDRESS_WITH_LOGIN};

use crate::error::IntegrationsError;
use crate::models::RepoRef;
use crate::oauth::percent_decode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    GitHub,
    GitLab,
    Bitbucket,
    AzureDevOps,
    Codeberg,
}

/// Which provider (if any) hosts this remote URL.
pub fn detect_provider(remote_url: &str) -> Option<Provider> {
    if parse_github_repo(remote_url).is_some() {
        Some(Provider::GitHub)
    } else if parse_gitlab_repo(remote_url).is_some() {
        Some(Provider::GitLab)
    } else if parse_bitbucket_repo(remote_url).is_some() {
        Some(Provider::Bitbucket)
    } else if parse_azure_repo(remote_url).is_some() {
        Some(Provider::AzureDevOps)
    } else if parse_codeberg_repo(remote_url).is_some() {
        Some(Provider::Codeberg)
    } else {
        None
    }
}

/// Parse a GitHub remote URL into `(owner, repo)`.
///
/// Handles the shapes `git remote -v` actually prints:
/// - `https://github.com/owner/repo(.git)` (also `http://`, `user@`,
///   trailing `/`)
/// - `git@github.com:owner/repo(.git)`
/// - `ssh://git@github.com/owner/repo(.git)`
///
/// Returns None for non-github.com hosts, malformed URLs, or paths that
/// are not exactly `owner/repo`.
pub fn parse_github_repo(remote_url: &str) -> Option<RepoRef> {
    let url = remote_url.trim();
    if url.is_empty() {
        return None;
    }
    // scp-style: git@github.com:owner/repo.git
    if let Some(rest) = strip_scheme_prefix(url, "git@") {
        let (host, path) = rest.split_once(':')?;
        if !is_github_host(host) {
            return None;
        }
        return split_owner_repo(path);
    }
    // ssh://git@github.com/owner/repo.git (optional user part)
    if let Some(rest) = strip_scheme_prefix(url, "ssh://") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once('/')?;
        if !is_github_host(host) {
            return None;
        }
        return split_owner_repo(path);
    }
    // http(s)://[user@]github.com/owner/repo(.git)
    let rest = strip_scheme_prefix(url, "https://").or_else(|| strip_scheme_prefix(url, "http://"))?;
    let rest = strip_user_info(rest);
    let (host, path) = rest.split_once('/')?;
    if !is_github_host(host) {
        return None;
    }
    split_owner_repo(path)
}

/// Parse a Codeberg remote URL (any shape `git remote -v` prints) into
/// `(owner, repo)`.
pub fn parse_codeberg_repo(remote_url: &str) -> Option<RepoRef> {
    let (host, path) = parse_host_path(remote_url)?;
    if !host.eq_ignore_ascii_case("codeberg.org") {
        return None;
    }
    split_owner_repo(&path)
}

/// Parse a GitLab remote URL into a `RepoRef`. Same URL shapes as
/// [`parse_github_repo`], host must be `gitlab.com`. GitLab project paths
/// may be nested (`group/subgroup/project`): the last segment is the
/// project name, everything before it (joined with `/`) is the owner —
/// so `RepoRef::full_name()` reproduces the full namespace path that the
/// REST API's URL-encoded project id needs.
///
/// Returns None for non-gitlab.com hosts (self-hosted instances are not
/// detected — they go through `GitLabAdapter::with_base_url`), one-segment
/// paths (user profiles), or malformed URLs.
pub fn parse_gitlab_repo(remote_url: &str) -> Option<RepoRef> {
    let url = remote_url.trim();
    if url.is_empty() {
        return None;
    }
    // scp-style: git@gitlab.com:group/sub/project.git
    if let Some(rest) = strip_scheme_prefix(url, "git@") {
        let (host, path) = rest.split_once(':')?;
        if !is_gitlab_host(host) {
            return None;
        }
        return split_namespace_project(path);
    }
    // ssh://git@gitlab.com/group/sub/project.git (optional user part)
    if let Some(rest) = strip_scheme_prefix(url, "ssh://") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once('/')?;
        if !is_gitlab_host(host) {
            return None;
        }
        return split_namespace_project(path);
    }
    // http(s)://[user@]gitlab.com/group/sub/project(.git)
    let rest = strip_scheme_prefix(url, "https://").or_else(|| strip_scheme_prefix(url, "http://"))?;
    let rest = strip_user_info(rest);
    let (host, path) = rest.split_once('/')?;
    if !is_gitlab_host(host) {
        return None;
    }
    split_namespace_project(path)
}

/// Case-insensitive scheme strip; None when the prefix does not match.
fn strip_scheme_prefix<'a>(url: &'a str, prefix: &str) -> Option<&'a str> {
    if url.len() >= prefix.len() && url[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&url[prefix.len()..])
    } else {
        None
    }
}

/// Drop a leading `user@` / `user:pass@` userinfo part.
fn strip_user_info(rest: &str) -> &str {
    match rest.find('@') {
        // Only strip when the @ precedes any path separator (userinfo).
        Some(at) if !rest[..at].contains('/') => &rest[at + 1..],
        _ => rest,
    }
}

fn is_github_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("github.com")
}

fn is_gitlab_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("gitlab.com")
}

fn is_bitbucket_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("bitbucket.org")
}

/// Azure DevOps SSH host (`ssh.dev.azure.com`). The HTTPS cloud host is
/// checked inline in [`parse_azure_repo`] (it also accepts the legacy
/// `{org}.visualstudio.com` VSTS subdomains).
fn is_azure_ssh_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("ssh.dev.azure.com")
}

/// Parse a Bitbucket Cloud remote URL into a `RepoRef`. Same URL shapes
/// as [`parse_github_repo`], host must be `bitbucket.org`. Bitbucket
/// paths are exactly `workspace/repo` (no nesting) — `split_owner_repo`.
///
/// Returns None for non-bitbucket.org hosts, malformed URLs, or paths
/// that are not exactly two segments. Bitbucket Server hosts are NOT
/// detected (cloud-only integration).
pub fn parse_bitbucket_repo(remote_url: &str) -> Option<RepoRef> {
    let url = remote_url.trim();
    if url.is_empty() {
        return None;
    }
    // scp-style: git@bitbucket.org:workspace/repo.git
    if let Some(rest) = strip_scheme_prefix(url, "git@") {
        let (host, path) = rest.split_once(':')?;
        if !is_bitbucket_host(host) {
            return None;
        }
        return split_owner_repo(path);
    }
    // ssh://git@bitbucket.org/workspace/repo.git (optional user part)
    if let Some(rest) = strip_scheme_prefix(url, "ssh://") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once('/')?;
        if !is_bitbucket_host(host) {
            return None;
        }
        return split_owner_repo(path);
    }
    // http(s)://[user@]bitbucket.org/workspace/repo(.git)
    let rest = strip_scheme_prefix(url, "https://").or_else(|| strip_scheme_prefix(url, "http://"))?;
    let rest = strip_user_info(rest);
    let (host, path) = rest.split_once('/')?;
    if !is_bitbucket_host(host) {
        return None;
    }
    split_owner_repo(path)
}

/// Parse an Azure DevOps remote URL into a `RepoRef`. Azure repos are
/// addressed by three segments (`organization/project/repository`), so
/// org + project fold into the owner (`owner = "org/project"`, mirroring
/// the GitLab nested-owner precedent) — `RepoRef::full_name()` is then
/// `org/project/repo`, and the adapter splits the owner back into
/// `(org, project)` per request.
///
/// Handles the shapes `git remote -v` actually prints:
/// - `https://dev.azure.com/{org}/{project}/_git/{repo}`
/// - `https://{org}.visualstudio.com/{project}/_git/{repo}` (legacy VSTS,
///   and the `DefaultCollection/{project}` form)
/// - `git@ssh.dev.azure.com:v3/{org}/{project}/{repo}`
///
/// All normalize to the `dev.azure.com` API. Returns None for
/// non-Azure hosts, malformed URLs, or paths that are not the expected
/// segment count. Azure DevOps Server (on-prem) is NOT detected —
/// cloud-only integration.
pub fn parse_azure_repo(remote_url: &str) -> Option<RepoRef> {
    let url = remote_url.trim();
    if url.is_empty() {
        return None;
    }
    // scp-style: git@ssh.dev.azure.com:v3/{org}/{project}/{repo}
    if let Some(rest) = strip_scheme_prefix(url, "git@") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once(':')?;
        if !is_azure_ssh_host(host) {
            return None;
        }
        return azure_ssh_path(path);
    }
    // ssh://[user@]ssh.dev.azure.com/v3/{org}/{project}/{repo}
    if let Some(rest) = strip_scheme_prefix(url, "ssh://") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once('/')?;
        if !is_azure_ssh_host(host) {
            return None;
        }
        return azure_ssh_path(path);
    }
    // http(s)://[user@]dev.azure.com/{org}/{project}/_git/{repo}
    //   or http(s)://[user@]{org}.visualstudio.com/[DefaultCollection/]{project}/_git/{repo}
    let rest = strip_scheme_prefix(url, "https://").or_else(|| strip_scheme_prefix(url, "http://"))?;
    let rest = strip_user_info(rest);
    let (host, path) = rest.split_once('/')?;
    let lower = host.to_ascii_lowercase();
    if lower == "dev.azure.com" {
        return azure_https_path(None, path);
    }
    if let Some(org) = lower.strip_suffix(".visualstudio.com").filter(|o| !o.is_empty()) {
        return azure_https_path(Some(org), path);
    }
    None
}

/// SSH remainder: `v3/{org}/{project}/{repo}` (the `v3/` prefix is
/// optional) → exactly three segments, org + project folded into owner.
fn azure_ssh_path(path: &str) -> Option<RepoRef> {
    azure_three_segments(path.trim_start_matches("v3/"))
}

/// HTTPS remainder after the host. `org` is `Some` for the legacy VSTS
/// subdomain form (`{project}/_git/{repo}` or
/// `DefaultCollection/{project}/_git/{repo}`), `None` for the
/// `dev.azure.com` form (`{org}/{project}/_git/{repo}`).
fn azure_https_path(org: Option<&str>, path: &str) -> Option<RepoRef> {
    let (prefix, repo) = match path.strip_prefix("_git/") {
        Some(repo) => ("", repo),
        None => path.split_once("/_git/")?,
    };
    let repo = trim_azure_repo(repo);
    if repo.is_empty() {
        return None;
    }
    let mut parts = prefix.split('/').map(str::trim).filter(|p| !p.is_empty()).peekable();
    let org = match org {
        Some(org) => {
            parts.next_if(|part| part.eq_ignore_ascii_case("DefaultCollection"));
            org
        }
        None => parts.next()?,
    };
    // Azure leaves the project out when the repository has the same name.
    let project = parts.next().unwrap_or(repo);
    if parts.next().is_some() {
        return None;
    }
    let owner = format!("{org}/{project}");
    // Names with spaces arrive as `My%20Project`.
    Some(RepoRef::new(percent_decode(&owner), percent_decode(repo)))
}

/// Exactly three non-empty segments (`org/project/repo`), org + project
/// folded into the owner.
fn azure_three_segments(path: &str) -> Option<RepoRef> {
    let path = trim_azure_repo(path);
    let parts: Vec<&str> = path.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() != 3 {
        return None;
    }
    Some(RepoRef::new(percent_decode(&format!("{}/{}", parts[0], parts[1])), percent_decode(parts[2])))
}

/// Strip a trailing `/` and an optional `.git` suffix from a repo path.
fn trim_azure_repo(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.strip_suffix(".git").unwrap_or(path)
}

/// `owner/repo` with optional `.git` suffix and trailing slashes; exactly
/// two non-empty segments.
fn split_owner_repo(path: &str) -> Option<RepoRef> {
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let owner = parts.next()?.trim();
    let name = parts.next()?.trim();
    if owner.is_empty() || name.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(RepoRef::new(owner.to_string(), name.to_string()))
}

/// GitLab project path → `RepoRef`: ≥2 segments, last = name, all before
/// joined with `/` = owner (nested groups fold into the owner).
fn split_namespace_project(path: &str) -> Option<RepoRef> {
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').map(str::trim).collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let (name, owner_parts) = parts.split_last()?;
    Some(RepoRef::new(owner_parts.join("/"), name.to_string()))
}

// ---- Self-hosted servers (part 5n) ----

/// A remote resolved to a provider + repo + (for self-hosted servers)
/// the derived API base URL. `api_base: None` means the cloud default
/// (`GitHubAdapter::new` / `GitLabAdapter::new`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHosting {
    pub provider: Provider,
    pub repo: RepoRef,
    pub api_base: Option<String>,
}

/// Resolve a remote URL to a hosting target.
///
/// Cloud hosts win (a configured server never shadows github.com /
/// gitlab.com / bitbucket.org). Otherwise the origin's host (case-insensitive, port
/// included) is matched against `github_root` / `gitlab_root` —
/// configured server root URLs from settings; on a match the repo is
/// parsed GitHub-style (exactly two segments) or GitLab-style (nested
/// groups allowed) and the API base is derived from the root. If both
/// roots share a host, GitHub is checked first. `None` = no match.
pub fn resolve_hosting(
    remote_url: &str,
    github_root: Option<&str>,
    gitlab_root: Option<&str>,
) -> Option<ResolvedHosting> {
    if let Some(repo) = parse_github_repo(remote_url) {
        return Some(ResolvedHosting { provider: Provider::GitHub, repo, api_base: None });
    }
    if let Some(repo) = parse_gitlab_repo(remote_url) {
        return Some(ResolvedHosting { provider: Provider::GitLab, repo, api_base: None });
    }
    if let Some(repo) = parse_bitbucket_repo(remote_url) {
        return Some(ResolvedHosting { provider: Provider::Bitbucket, repo, api_base: None });
    }
    if let Some(repo) = parse_azure_repo(remote_url) {
        return Some(ResolvedHosting { provider: Provider::AzureDevOps, repo, api_base: None });
    }
    if let Some(repo) = parse_codeberg_repo(remote_url) {
        return Some(ResolvedHosting { provider: Provider::Codeberg, repo, api_base: None });
    }
    let (host, path) = parse_host_path(remote_url)?;
    if let Some(root) = github_root {
        if root_matches_host(root, &host) {
            let repo = split_owner_repo(&path)?;
            let api_base = api_base(Provider::GitHub, root).ok()?;
            return Some(ResolvedHosting { provider: Provider::GitHub, repo, api_base: Some(api_base) });
        }
    }
    if let Some(root) = gitlab_root {
        if root_matches_host(root, &host) {
            let repo = split_namespace_project(&path)?;
            let api_base = api_base(Provider::GitLab, root).ok()?;
            return Some(ResolvedHosting { provider: Provider::GitLab, repo, api_base: Some(api_base) });
        }
    }
    None
}

/// Validate + normalize a user-entered server root URL. `Ok(None)` =
/// cleared (empty input). Requires an `http://`/`https://` scheme,
/// rejects whitespace, query strings and fragments, and a missing
/// host; an optional path prefix is allowed (GHES behind a reverse
/// proxy at `/github` is real). Trailing `/` is stripped. Callers
/// store the normalized value; `api_base` derives from it.
pub fn normalize_server_root(input: &str) -> Result<Option<String>, IntegrationsError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let after_scheme = strip_scheme_prefix(trimmed, "https://")
        .or_else(|| strip_scheme_prefix(trimmed, "http://"))
        .ok_or_else(|| IntegrationsError::Config("server URL must start with http:// or https://".into()))?;
    if trimmed.contains(|c: char| c.is_whitespace()) {
        return Err(IntegrationsError::Config("server URL cannot contain whitespace".into()));
    }
    if trimmed.contains('?') || trimmed.contains('#') {
        return Err(IntegrationsError::Config("server URL cannot contain a query string or fragment".into()));
    }
    if has_login(trimmed) {
        return Err(IntegrationsError::Config(ADDRESS_WITH_LOGIN.into()));
    }
    let host = after_scheme.split('/').next().unwrap_or("");
    if host.is_empty() {
        return Err(IntegrationsError::Config("server URL has no host".into()));
    }
    Ok(Some(trimmed.trim_end_matches('/').to_string()))
}

/// Derive the REST API base URL for a server root: `{root}/api/v3`
/// (GitHub Enterprise Server) or `{root}/api/v4` (GitLab). A root that
/// already ends in `/api/vN` (any N — lenient paste of a full API
/// base) is used as-is.
pub fn api_base(provider: Provider, root: &str) -> Result<String, IntegrationsError> {
    let root = root.trim().trim_end_matches('/');
    if root.is_empty() {
        return Err(IntegrationsError::Config("server URL is empty".into()));
    }
    // Provider check first: Bitbucket Server is out of scope (cloud-only
    // integration) and no root shape may slip an API base
    // through (incl. the lenient `/api/vN` passthrough below).
    let suffix = match provider {
        Provider::GitHub => "/api/v3",
        Provider::GitLab => "/api/v4",
        Provider::Bitbucket => {
            return Err(IntegrationsError::Unsupported(
                "Bitbucket Server (this integration is Bitbucket Cloud only)".into(),
            ));
        }
        Provider::AzureDevOps => {
            return Err(IntegrationsError::Unsupported(
                "Azure DevOps Server (this integration is Azure DevOps Services only)".into(),
            ));
        }
        Provider::Codeberg => {
            return Err(IntegrationsError::Unsupported(
                "a self-hosted Forgejo server (this integration is codeberg.org only)".into(),
            ));
        }
    };
    let lower = root.to_ascii_lowercase();
    if let Some(idx) = lower.rfind("/api/v") {
        let tail = &lower[idx + "/api/v".len()..];
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            return Ok(root.to_string());
        }
    }
    Ok(format!("{root}{suffix}"))
}

/// Parse any supported remote shape into `(host, path)`, provider-
/// agnostic. Same three shapes as the cloud parsers: scp
/// (`git@host:path`), `ssh://[user@]host/path`, `http(s)://[user@]host/
/// path`. Host keeps its port if written.
fn parse_host_path(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if let Some(rest) = strip_scheme_prefix(url, "git@") {
        let (host, path) = rest.split_once(':')?;
        return Some((host.to_string(), path.to_string()));
    }
    if let Some(rest) = strip_scheme_prefix(url, "ssh://") {
        let rest = strip_user_info(rest);
        let (host, path) = rest.split_once('/')?;
        return Some((host.to_string(), path.to_string()));
    }
    let rest = strip_scheme_prefix(url, "https://").or_else(|| strip_scheme_prefix(url, "http://"))?;
    let rest = strip_user_info(rest);
    let (host, path) = rest.split_once('/')?;
    Some((host.to_string(), path.to_string()))
}

/// Case-insensitive host match between a configured server root and an
/// origin host (port included on both sides). Roots without a usable
/// scheme never match.
fn root_matches_host(root: &str, host: &str) -> bool {
    let Some(rest) = strip_scheme_prefix(root, "https://").or_else(|| strip_scheme_prefix(root, "http://"))
    else {
        return false;
    };
    let root_host = strip_user_info(rest).split('/').next().unwrap_or("");
    !root_host.is_empty() && root_host.eq_ignore_ascii_case(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn azure_repo_named_like_its_project_has_a_short_address() {
        for url in [
            "https://dev.azure.com/org/_git/shop",
            "https://org@dev.azure.com/org/_git/shop",
            "https://org.visualstudio.com/_git/shop",
            "https://org.visualstudio.com/DefaultCollection/_git/shop",
        ] {
            assert_eq!(parse_azure_repo(url), Some(RepoRef::new("org/shop", "shop")), "{url}");
        }
        assert_eq!(parse_azure_repo("https://dev.azure.com/_git/shop"), None);
    }

    #[test]
    fn azure_names_with_spaces_are_decoded() {
        for url in [
            "https://dev.azure.com/org/My%20Project/_git/My%20Repo",
            "git@ssh.dev.azure.com:v3/org/My%20Project/My%20Repo",
        ] {
            assert_eq!(parse_azure_repo(url), Some(RepoRef::new("org/My Project", "My Repo")), "{url}");
        }
    }

    #[test]
    fn codeberg_shapes() {
        for url in [
            "https://codeberg.org/forgejo/forgejo",
            "https://ann@Codeberg.org/forgejo/forgejo.git/",
            "git@codeberg.org:forgejo/forgejo.git",
            "ssh://git@codeberg.org/forgejo/forgejo.git",
        ] {
            assert_eq!(parse_codeberg_repo(url), Some(RepoRef::new("forgejo", "forgejo")), "{url}");
            assert_eq!(detect_provider(url), Some(Provider::Codeberg), "{url}");
            let resolved = resolve_hosting(url, None, None).unwrap();
            assert_eq!((resolved.provider, resolved.api_base), (Provider::Codeberg, None));
        }
        for url in [
            "https://codeberg.org/forgejo",
            "https://codeberg.page/a/b",
            "https://example.org/codeberg.org/a/b",
        ] {
            assert_eq!(parse_codeberg_repo(url), None, "{url}");
        }
    }

    #[test]
    fn https_variants() {
        let expect = || Some(RepoRef::new("owner", "repo"));
        assert_eq!(parse_github_repo("https://github.com/owner/repo.git"), expect());
        assert_eq!(parse_github_repo("https://github.com/owner/repo"), expect());
        assert_eq!(parse_github_repo("http://github.com/owner/repo.git"), expect());
        assert_eq!(parse_github_repo("https://user@github.com/owner/repo.git"), expect());
        assert_eq!(parse_github_repo("https://GitHub.COM/owner/repo/"), expect());
    }

    #[test]
    fn ssh_variants() {
        let expect = || Some(RepoRef::new("owner", "repo"));
        assert_eq!(parse_github_repo("git@github.com:owner/repo.git"), expect());
        assert_eq!(parse_github_repo("ssh://git@github.com/owner/repo.git"), expect());
        assert_eq!(parse_github_repo("ssh://github.com/owner/repo"), expect());
    }

    #[test]
    fn non_github_and_malformed_are_none() {
        assert_eq!(parse_github_repo("https://gitlab.com/owner/repo.git"), None);
        assert_eq!(parse_github_repo("git@gitlab.com:owner/repo.git"), None);
        assert_eq!(parse_github_repo("https://github.example.com/owner/repo"), None);
        assert_eq!(parse_github_repo("https://github.com/owner/repo/extra"), None);
        assert_eq!(parse_github_repo("https://github.com/owner"), None);
        assert_eq!(parse_github_repo("https://github.com/"), None);
        assert_eq!(parse_github_repo("not a url"), None);
        assert_eq!(parse_github_repo(""), None);
        assert_eq!(parse_github_repo("  "), None);
    }

    #[test]
    fn detect_provider_matches_parse() {
        assert_eq!(detect_provider("git@github.com:a/b.git"), Some(Provider::GitHub));
        // bitbucket.org was the "unsupported" placeholder before 6h — now
        // detected as the Bitbucket cloud provider.
        assert_eq!(detect_provider("https://bitbucket.org/a/b"), Some(Provider::Bitbucket));
    }

    // ---- GitLab (part 5k) ----

    #[test]
    fn gitlab_https_variants() {
        let expect = || Some(RepoRef::new("owner", "repo"));
        assert_eq!(parse_gitlab_repo("https://gitlab.com/owner/repo.git"), expect());
        assert_eq!(parse_gitlab_repo("https://gitlab.com/owner/repo"), expect());
        assert_eq!(parse_gitlab_repo("http://gitlab.com/owner/repo.git"), expect());
        assert_eq!(parse_gitlab_repo("https://user@gitlab.com/owner/repo.git"), expect());
        assert_eq!(parse_gitlab_repo("https://GitLab.COM/owner/repo/"), expect());
    }

    #[test]
    fn gitlab_ssh_variants() {
        let expect = || Some(RepoRef::new("owner", "repo"));
        assert_eq!(parse_gitlab_repo("git@gitlab.com:owner/repo.git"), expect());
        assert_eq!(parse_gitlab_repo("ssh://git@gitlab.com/owner/repo.git"), expect());
        assert_eq!(parse_gitlab_repo("ssh://gitlab.com/owner/repo"), expect());
    }

    #[test]
    fn gitlab_nested_groups_fold_into_owner() {
        assert_eq!(
            parse_gitlab_repo("https://gitlab.com/group/sub/project.git"),
            Some(RepoRef::new("group/sub", "project"))
        );
        assert_eq!(parse_gitlab_repo("git@gitlab.com:a/b/c/d.git"), Some(RepoRef::new("a/b/c", "d")));
        // full_name() reproduces the REST API's namespace path.
        let r = parse_gitlab_repo("https://gitlab.com/group/sub/project").unwrap();
        assert_eq!(r.full_name(), "group/sub/project");
    }

    #[test]
    fn gitlab_non_gitlab_and_malformed_are_none() {
        assert_eq!(parse_gitlab_repo("https://github.com/owner/repo.git"), None);
        // One segment = user profile page, not a repo.
        assert_eq!(parse_gitlab_repo("https://gitlab.com/owner"), None);
        // Self-hosted GitLab is not detected (with_base_url covers it).
        assert_eq!(parse_gitlab_repo("https://gitlab.example.com/owner/repo"), None);
        assert_eq!(parse_gitlab_repo("https://gitlab.com/"), None);
        assert_eq!(parse_gitlab_repo("not a url"), None);
        assert_eq!(parse_gitlab_repo(""), None);
    }

    #[test]
    fn detect_provider_covers_all_three() {
        assert_eq!(detect_provider("git@github.com:a/b.git"), Some(Provider::GitHub));
        assert_eq!(detect_provider("https://gitlab.com/a/b"), Some(Provider::GitLab));
        assert_eq!(detect_provider("git@gitlab.com:group/sub/b.git"), Some(Provider::GitLab));
        assert_eq!(detect_provider("https://bitbucket.org/a/b"), Some(Provider::Bitbucket));
    }

    // ---- Self-hosted servers (part 5n) ----

    #[test]
    fn normalize_server_root_shapes() {
        // Trailing slash stripped; http accepted; case preserved.
        assert_eq!(
            normalize_server_root("https://Git.Corp.example/").unwrap().as_deref(),
            Some("https://Git.Corp.example")
        );
        assert_eq!(
            normalize_server_root("http://git.corp.example").unwrap().as_deref(),
            Some("http://git.corp.example")
        );
        // Path prefix allowed (reverse-proxy subpath hosting).
        assert_eq!(
            normalize_server_root("https://corp.example/github").unwrap().as_deref(),
            Some("https://corp.example/github")
        );
        // Port allowed.
        assert_eq!(
            normalize_server_root("https://git.corp.example:8443").unwrap().as_deref(),
            Some("https://git.corp.example:8443")
        );
        // Empty / whitespace-only clears.
        assert_eq!(normalize_server_root("").unwrap(), None);
        assert_eq!(normalize_server_root("   ").unwrap(), None);
    }

    #[test]
    fn normalize_server_root_rejects_bad_shapes() {
        for bad in [
            "git.corp.example",               // no scheme
            "ftp://git.corp.example",         // wrong scheme
            "https://",                       // no host
            "https:///path",                  // no host
            "https://git.corp.example/a b",   // whitespace
            "https://git.corp.example?x=1",   // query
            "https://git.corp.example#frag",  // fragment
            "https://me:pw@git.corp.example", // a password in a file and on the screen
        ] {
            let err = normalize_server_root(bad).unwrap_err();
            assert!(matches!(err, IntegrationsError::Config(_)), "{bad}: {err:?}");
        }
    }

    #[test]
    fn api_base_derivation() {
        assert_eq!(
            api_base(Provider::GitHub, "https://git.corp.example").unwrap(),
            "https://git.corp.example/api/v3"
        );
        assert_eq!(
            api_base(Provider::GitLab, "https://git.corp.example").unwrap(),
            "https://git.corp.example/api/v4"
        );
        // Path prefix + trailing slash compose.
        assert_eq!(
            api_base(Provider::GitHub, "https://corp.example/github/").unwrap(),
            "https://corp.example/github/api/v3"
        );
        // Lenient: an already-suffixed API base passes through.
        assert_eq!(
            api_base(Provider::GitHub, "https://git.corp.example/api/v3").unwrap(),
            "https://git.corp.example/api/v3"
        );
        assert_eq!(
            api_base(Provider::GitLab, "https://git.corp.example/api/v4").unwrap(),
            "https://git.corp.example/api/v4"
        );
        // Empty root is a Config error.
        assert!(matches!(api_base(Provider::GitHub, "  "), Err(IntegrationsError::Config(_))));
        // Bitbucket is cloud-only: no API base for any root shape, including
        // the lenient `/api/vN` form.
        for root in ["https://bitbucket.example", "https://bitbucket.example/api/v2"] {
            let err = api_base(Provider::Bitbucket, root).unwrap_err();
            assert!(matches!(err, IntegrationsError::Unsupported(_)), "{root}: {err:?}");
        }
    }

    #[test]
    fn bitbucket_remote_shapes() {
        let expect = || Some(RepoRef::new("workspace", "repo"));
        assert_eq!(parse_bitbucket_repo("https://bitbucket.org/workspace/repo.git"), expect());
        assert_eq!(parse_bitbucket_repo("https://bitbucket.org/workspace/repo"), expect());
        assert_eq!(parse_bitbucket_repo("http://bitbucket.org/workspace/repo.git"), expect());
        assert_eq!(parse_bitbucket_repo("https://user@bitbucket.org/workspace/repo.git"), expect());
        assert_eq!(parse_bitbucket_repo("https://BitBucket.ORG/workspace/repo/"), expect());
        assert_eq!(parse_bitbucket_repo("git@bitbucket.org:workspace/repo.git"), expect());
        assert_eq!(parse_bitbucket_repo("ssh://git@bitbucket.org/workspace/repo.git"), expect());
        // Not bitbucket.org, not exactly two segments, malformed.
        assert_eq!(parse_bitbucket_repo("https://github.com/owner/repo"), None);
        assert_eq!(parse_bitbucket_repo("https://bitbucket.org/workspace/group/repo"), None);
        assert_eq!(parse_bitbucket_repo("https://bitbucket.org/workspace"), None);
        assert_eq!(parse_bitbucket_repo(""), None);
        // detect_provider routes bitbucket.org origins.
        assert_eq!(detect_provider("git@bitbucket.org:workspace/repo.git"), Some(Provider::Bitbucket));
        assert_eq!(detect_provider("https://gitlab.com/group/sub/project.git"), Some(Provider::GitLab));
    }

    // ---- Azure DevOps (part 6i) ----

    #[test]
    fn azure_dev_azure_com_shapes() {
        // {org}/{project}/_git/{repo} → owner "org/project".
        assert_eq!(
            parse_azure_repo("https://dev.azure.com/myorg/myproject/_git/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        assert_eq!(
            parse_azure_repo("https://dev.azure.com/myorg/myproject/_git/myrepo.git"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        // Trailing slash + userinfo + case-insensitive host.
        assert_eq!(
            parse_azure_repo("https://user@Dev.Azure.Com/myorg/myproject/_git/myrepo/"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        let r = parse_azure_repo("https://dev.azure.com/myorg/myproject/_git/myrepo").unwrap();
        assert_eq!(r.full_name(), "myorg/myproject/myrepo");
    }

    #[test]
    fn azure_visualstudio_com_shapes() {
        // Legacy VSTS subdomain: org from the host, project from the path.
        assert_eq!(
            parse_azure_repo("https://myorg.visualstudio.com/myproject/_git/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        // DefaultCollection legacy form: project is the last prefix segment.
        assert_eq!(
            parse_azure_repo("https://myorg.visualstudio.com/DefaultCollection/myproject/_git/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        assert_eq!(
            parse_azure_repo("https://myorg.visualstudio.com/myproject/_git/myrepo.git"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
    }

    #[test]
    fn azure_ssh_shapes() {
        // git@ssh.dev.azure.com:v3/{org}/{project}/{repo}
        assert_eq!(
            parse_azure_repo("git@ssh.dev.azure.com:v3/myorg/myproject/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        assert_eq!(
            parse_azure_repo("git@ssh.dev.azure.com:v3/myorg/myproject/myrepo.git"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        // ssh:// form.
        assert_eq!(
            parse_azure_repo("ssh://git@ssh.dev.azure.com/v3/myorg/myproject/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
        // v3/ prefix optional.
        assert_eq!(
            parse_azure_repo("git@ssh.dev.azure.com:myorg/myproject/myrepo"),
            Some(RepoRef::new("myorg/myproject", "myrepo"))
        );
    }

    #[test]
    fn azure_non_azure_and_malformed_are_none() {
        assert_eq!(parse_azure_repo("https://github.com/owner/repo"), None);
        assert_eq!(parse_azure_repo("https://bitbucket.org/workspace/repo"), None);
        // dev.azure.com needs exactly {org}/{project}/_git/{repo}.
        assert_eq!(parse_azure_repo("https://dev.azure.com/onlyone"), None);
        assert_eq!(parse_azure_repo("https://dev.azure.com/org/proj/extra/_git/repo"), None);
        // No _git marker.
        assert_eq!(parse_azure_repo("https://dev.azure.com/org/proj/repo"), None);
        // Empty repo segment.
        assert_eq!(parse_azure_repo("https://dev.azure.com/org/proj/_git/"), None);
        // SSH needs exactly three segments.
        assert_eq!(parse_azure_repo("git@ssh.dev.azure.com:v3/org/repo"), None);
        // Wrong SSH host.
        assert_eq!(parse_azure_repo("git@github.com:org/proj/repo"), None);
        // Empty visualstudio subdomain.
        assert_eq!(parse_azure_repo("https://.visualstudio.com/proj/_git/repo"), None);
        assert_eq!(parse_azure_repo(""), None);
        assert_eq!(parse_azure_repo("not a url"), None);
    }

    #[test]
    fn azure_detect_provider_and_resolve() {
        assert_eq!(detect_provider("https://dev.azure.com/o/p/_git/r"), Some(Provider::AzureDevOps));
        assert_eq!(detect_provider("git@ssh.dev.azure.com:v3/o/p/r"), Some(Provider::AzureDevOps));
        assert_eq!(detect_provider("https://o.visualstudio.com/p/_git/r"), Some(Provider::AzureDevOps));
        // Cloud arm: api_base stays None, configured roots never shadow.
        let r = resolve_hosting(
            "https://dev.azure.com/o/p/_git/r",
            Some("https://git.corp.example"),
            Some("https://gl.corp.example"),
        )
        .unwrap();
        assert_eq!(r.provider, Provider::AzureDevOps);
        assert_eq!(r.api_base, None);
        assert_eq!(r.repo.full_name(), "o/p/r");
    }

    #[test]
    fn azure_api_base_unsupported() {
        // Cloud-only: no API base for any root shape.
        for root in ["https://dev.azure.com", "https://myorg.visualstudio.com", "https://tfs.corp.example"] {
            let err = api_base(Provider::AzureDevOps, root).unwrap_err();
            assert!(matches!(err, IntegrationsError::Unsupported(_)), "{root}: {err:?}");
        }
    }

    #[test]
    fn resolve_bitbucket_cloud() {
        // Cloud arm: no roots involved, api_base stays None.
        let r = resolve_hosting("https://bitbucket.org/workspace/repo.git", None, None).unwrap();
        assert_eq!(r.provider, Provider::Bitbucket);
        assert_eq!(r.api_base, None);
        assert_eq!(r.repo.full_name(), "workspace/repo");
        // Configured roots never shadow the cloud host (hosts differ).
        let r = resolve_hosting(
            "https://bitbucket.org/workspace/repo.git",
            Some("https://git.corp.example"),
            Some("https://gl.corp.example"),
        )
        .unwrap();
        assert_eq!(r.provider, Provider::Bitbucket);
    }

    #[test]
    fn resolve_cloud_wins_over_configured_roots() {
        let r = resolve_hosting(
            "https://github.com/owner/repo.git",
            Some("https://github.com"),
            Some("https://gitlab.com"),
        )
        .unwrap();
        assert_eq!(r.provider, Provider::GitHub);
        assert_eq!(r.api_base, None, "cloud must keep the default adapter");
        assert_eq!(r.repo.full_name(), "owner/repo");
    }

    #[test]
    fn resolve_github_enterprise() {
        let r =
            resolve_hosting("https://git.corp.example/team/app.git", Some("https://git.corp.example"), None)
                .unwrap();
        assert_eq!(r.provider, Provider::GitHub);
        assert_eq!(r.repo.full_name(), "team/app");
        assert_eq!(r.api_base.as_deref(), Some("https://git.corp.example/api/v3"));
        // All three remote shapes.
        for url in [
            "git@git.corp.example:team/app.git",
            "ssh://git@git.corp.example/team/app",
            "https://user@git.corp.example/team/app/",
        ] {
            let r = resolve_hosting(url, Some("https://git.corp.example"), None).unwrap();
            assert_eq!(r.repo.full_name(), "team/app", "{url}");
        }
        // Host match is case-insensitive.
        assert!(resolve_hosting(
            "https://GIT.CORP.EXAMPLE/team/app.git",
            Some("https://git.corp.example"),
            None
        )
        .is_some());
    }

    #[test]
    fn resolve_self_hosted_gitlab() {
        let r =
            resolve_hosting("git@gitlab.internal:g/sub/project.git", None, Some("https://gitlab.internal"))
                .unwrap();
        assert_eq!(r.provider, Provider::GitLab);
        // Nested groups fold into the owner; full_name() is the full path.
        assert_eq!(r.repo.full_name(), "g/sub/project");
        assert_eq!(r.api_base.as_deref(), Some("https://gitlab.internal/api/v4"));
    }

    #[test]
    fn resolve_mismatches_and_gaps() {
        // Host not configured → None.
        assert_eq!(
            resolve_hosting("https://git.corp.example/team/app.git", Some("https://other.example"), None),
            None
        );
        // Port matters.
        assert_eq!(
            resolve_hosting(
                "https://git.corp.example:8443/team/app.git",
                Some("https://git.corp.example"),
                None
            ),
            None
        );
        // No roots configured → cloud-only behaviour.
        assert_eq!(resolve_hosting("https://git.corp.example/team/app.git", None, None), None);
        // GitHub-style parse on a GHES host rejects 3-segment paths
        // (owner/repo only), while the GitLab root accepts nesting.
        assert_eq!(
            resolve_hosting("https://git.corp.example/a/b/c.git", Some("https://git.corp.example"), None),
            None
        );
        assert!(resolve_hosting(
            "https://git.corp.example/a/b/c.git",
            None,
            Some("https://git.corp.example")
        )
        .is_some());
        // Both roots on one host: GitHub checked first (documented).
        let r = resolve_hosting(
            "https://shared.example/team/app.git",
            Some("https://shared.example"),
            Some("https://shared.example"),
        )
        .unwrap();
        assert_eq!(r.provider, Provider::GitHub);
        // Garbage configured root never matches (no scheme).
        assert_eq!(
            resolve_hosting("https://git.corp.example/team/app.git", Some("git.corp.example"), None),
            None
        );
    }
}
