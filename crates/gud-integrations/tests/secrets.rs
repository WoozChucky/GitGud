//! What a server may do with a secret: nothing but take it. It cannot send it
//! on to another server, and not make an error message show it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use gud_integrations::{
    oauth, AzureDevOpsAdapter, BitbucketAdapter, CodebergAdapter, GitHubAdapter, GitLabAdapter,
    HostingAdapter, IntegrationsError, IssueTrackerAdapter, JiraAdapter, TrelloAdapter,
};

/// With characters that an address and base64 write in another way.
const TOKEN: &str = "SECRET+tok/en=0123456789&abc";

/// A server that gives the same answer to everything.
struct Server {
    address: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    async fn new(answer: impl Fn(&str) -> String + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let heard = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = Vec::new();
                let mut part = [0; 4096];
                while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                    match stream.read(&mut part).await {
                        Ok(read) if read > 0 => request.extend_from_slice(&part[..read]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request).to_string();
                let answer = answer(&request);
                heard.lock().unwrap().push(request);
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        Self { address, asked }
    }

    /// Sends everybody on to this place.
    async fn to(place: String, status: u16) -> Self {
        Self::new(move |_| {
            format!("HTTP/1.1 {status} Moved\r\nLocation: {place}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        })
        .await
    }

    async fn saying(status: u16, body: String) -> Self {
        Self::new(move |_| {
            format!(
                "HTTP/1.1 {status} So\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        })
        .await
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

const CLIENTS: [&str; 11] = [
    "GitHub",
    "GitLab",
    "GitLab after a sign-in",
    "Bitbucket",
    "Azure",
    "Codeberg",
    "Jira",
    "Jira in the cloud",
    "Trello",
    "device code",
    "token of a sign-in",
];

/// Who this token belongs to, asked by one kind of client.
async fn ask(client: &str, server: &str) -> Result<String, IntegrationsError> {
    let host: Box<dyn HostingAdapter> = match client {
        "GitHub" => Box::new(GitHubAdapter::with_base_url(server, TOKEN)?),
        "GitLab" => Box::new(GitLabAdapter::with_base_url(server, format!("glpat-{TOKEN}"))?),
        "GitLab after a sign-in" => Box::new(GitLabAdapter::with_base_url(server, TOKEN)?),
        "Bitbucket" => Box::new(BitbucketAdapter::with_base_url(server, TOKEN)?),
        "Azure" => Box::new(AzureDevOpsAdapter::with_base_url(server, TOKEN)?.for_organization("us")?),
        "Codeberg" => Box::new(CodebergAdapter::with_base_url(server, TOKEN)?),
        "Jira" => return Ok(JiraAdapter::with_base_url(server, TOKEN)?.whoami().await?.login),
        "Jira in the cloud" => {
            return Ok(JiraAdapter::with_base_url_cloud(server, "me@example.org", TOKEN)?
                .whoami()
                .await?
                .login)
        }
        "Trello" => return Ok(TrelloAdapter::with_base_url(server, TOKEN, TOKEN)?.whoami().await?.login),
        "device code" => {
            let code = oauth::DeviceCode {
                device_code: TOKEN.into(),
                user_code: "ABCD".into(),
                verification_uri: String::new(),
                expires_in: 20,
                interval: 0,
            };
            return Ok(oauth::wait_for_device_at(server, "id", &code).await?.access_token);
        }
        "token of a sign-in" => {
            return Ok(oauth::exchange_token_at(server, "id", TOKEN, TOKEN).await?.access_token)
        }
        other => panic!("{other}"),
    };
    Ok(host.whoami().await?.login)
}

#[tokio::test]
async fn no_secret_goes_on_to_another_server() {
    for client in CLIENTS {
        // 307 sends the body along, too.
        for status in [302, 307] {
            let other = Server::saying(200, r#"{"login":"other","username":"other"}"#.into()).await;
            let server = Server::to(format!("{}/elsewhere", other.address), status).await;
            let asked = tokio::time::timeout(Duration::from_secs(10), ask(client, &server.address));
            let error = asked.await.unwrap_or_else(|_| panic!("{client} asks on and on")).unwrap_err();
            assert!(other.asked().is_empty(), "{client}, {status}: the other server was asked");
            let said = error.to_string();
            assert!(!said.contains("SECRET"), "{client}: {said}");
            if client == "Azure" {
                // This is how it refuses a token.
                assert!(said.contains("did not accept this token"), "{said}");
            } else {
                assert!(said.contains(&other.address), "{client} does not say where to: {said}");
                assert!(!said.contains("elsewhere"), "{client}: {said}");
            }
        }
    }
}

#[tokio::test]
async fn a_server_may_have_moved_something_within_itself() {
    let server = Server::new(|request| {
        let (head, body) = match request.contains("/moved") {
            true => ("200 OK\r\n", r#"{"login":"me"}"#),
            false => ("301 Moved\r\nLocation: /moved\r\n", ""),
        };
        format!("HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    })
    .await;
    assert_eq!(ask("GitHub", &server.address).await.unwrap(), "me");
    let asked = server.asked();
    assert!(asked[1].contains(TOKEN), "the token stays with its server: {}", asked[1]);
    // The address may have a secret in it, as with Trello.
    assert!(!asked[1].to_lowercase().contains("referer"), "{}", asked[1]);
}

#[tokio::test]
async fn an_error_never_shows_a_part_of_a_secret() {
    for client in CLIENTS {
        let secret = match client {
            "GitLab" => format!("glpat-{TOKEN}"),
            _ => TOKEN.to_string(),
        };
        let forms = [
            secret.clone(),
            secret.bytes().map(|byte| format!("%{byte:02x}")).collect(),
            secret.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D").replace('&', "%26"),
            secret.replace('&', "\\u0026").replace('/', "\\/"),
            STANDARD.encode(&secret),
            STANDARD.encode(format!("me@example.org:{secret}")),
            URL_SAFE_NO_PAD.encode(format!(":{secret}")),
        ];
        for form in &forms {
            // Wherever the text is cut, also in the middle of the secret.
            for before in [0, 190, 280, 295, 299] {
                let body = format!("{}{form} was not good", ".".repeat(before));
                for status in [200, 400, 500] {
                    if client == "device code" && status == 500 {
                        continue; // it asks again
                    }
                    let server = Server::saying(status, body.clone()).await;
                    let said = ask(client, &server.address).await.unwrap_err().to_string();
                    for start in [&form[..4], "SECR"] {
                        assert!(!said.contains(start), "{client}, {status}, {before}: {said}");
                    }
                }
            }
        }
    }
}

/// GitHub sends requests for a repository that was renamed on to another path:
/// 301 for what is only read, 307 for the rest.
#[tokio::test]
async fn a_repository_may_have_been_renamed() {
    for status in [301, 307, 308] {
        let server = Server::new(move |request| {
            let (head, body) = match request.contains(" /repositories/7/") {
                true => (
                    "201 OK\r\n".to_string(),
                    r#"{"id":1,"body":"Hello","user":{"login":"me"},"created_at":"","html_url":""}"#,
                ),
                false => {
                    let path = "/repositories/7/issues/7/comments";
                    (format!("{status} Moved\r\nLocation: {path}\r\n"), "")
                }
            };
            format!("HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        })
        .await;
        let github = GitHubAdapter::with_base_url(&server.address, TOKEN).unwrap();
        let repo = gud_integrations::RepoRef::new("old", "name");
        if status == 301 {
            let _ = github.list_comments(&repo, 7).await; // what is in the answer is of no interest here
        } else {
            github.add_comment(&repo, 7, "Hello").await.unwrap();
        }
        let asked = server.asked();
        assert!(
            asked[0].contains(" /repos/old/name/") && asked[1].contains(" /repositories/7/"),
            "{asked:?}"
        );
        let method = |request: &str| request.split(' ').next().unwrap().to_string();
        assert_eq!(method(&asked[0]), method(&asked[1]), "{status}");
        assert!(asked[1].contains(TOKEN), "{status}: the token stays with its server");
        assert!(status == 301 || asked[1].contains("Hello"), "{status}: {}", asked[1]);
    }
}

/// With a slash more, or with its own address written out.
#[tokio::test]
async fn a_server_may_ask_for_another_way_to_write_its_address() {
    let server = Server::new(|request| {
        let host = request.lines().find_map(|line| line.strip_prefix("host: ")).unwrap_or_default();
        let path = request.split(' ').nth(1).unwrap_or_default();
        let (head, body) = match path.ends_with('/') {
            true => ("200 OK\r\n".to_string(), r#"{"username":"me"}"#),
            false => (format!("308 Moved\r\nLocation: http://{host}{path}/\r\n"), ""),
        };
        format!("HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    })
    .await;
    assert_eq!(ask("GitLab", &server.address).await.unwrap(), "me");
}
