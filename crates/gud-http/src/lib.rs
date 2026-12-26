//! The client that every request with a secret goes out with, and what is said
//! when one fails. A secret belongs to the server it was made for: it does not go
//! on to another one, and it is in no error.

mod address;
mod secrets;

use std::error::Error;
use std::fmt;
use std::iter::successors;
use std::time::Duration;

use reqwest::redirect::{Attempt, Policy};
use reqwest::{Client, Url};

pub use address::{has_login, is_same_address, is_same_server, ADDRESS_WITH_LOGIN};
pub use secrets::without;

const MOST_REDIRECTS: usize = 10;

/// The only way to a client: `clippy.toml` of the crates that ask servers
/// refuses the others, so that no test can reach a real one.
pub fn client(timeout: Duration) -> reqwest::Result<Client> {
    make(timeout, Policy::custom(stay))
}

/// For what anybody may ask, such as pictures. It goes wherever it is sent.
pub fn client_without_secrets(timeout: Duration) -> reqwest::Result<Client> {
    make(timeout, Policy::limited(MOST_REDIRECTS))
}

fn make(timeout: Duration, redirects: Policy) -> reqwest::Result<Client> {
    // An address may have a secret in it, which `Referer` would repeat.
    let builder = Client::builder().timeout(timeout).redirect(redirects).referer(false);
    #[cfg(feature = "test-hosts")]
    let builder = builder.proxy(only_this_computer());
    builder.build()
}

/// Follows a server only within itself. reqwest would take `Authorization` off
/// on the way to another one, but not a header with a name of its own, a body
/// or what is in the address.
fn stay(attempt: Attempt) -> reqwest::redirect::Action {
    let Some(first) = attempt.previous().first() else { return attempt.stop() };
    if first.origin() != attempt.url().origin() {
        let elsewhere = Elsewhere { from: origin(first), to: origin(attempt.url()) };
        attempt.error(elsewhere)
    } else if attempt.previous().len() > MOST_REDIRECTS {
        attempt.error("it was sent on too often")
    } else {
        attempt.follow()
    }
}

/// Scheme, host and port: the rest may be secret.
fn origin(address: &Url) -> String {
    address.origin().ascii_serialization()
}

/// A server wanted a request to go to another one.
#[derive(Debug, Clone, PartialEq)]
pub struct Elsewhere {
    pub from: String,
    pub to: String,
}

impl fmt::Display for Elsewhere {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self { from, to } = self;
        write!(f, "{from} sent GitGud on to {to}. That is another server, so nothing was sent there")
    }
}

impl Error for Elsewhere {}

impl Elsewhere {
    /// If that is why a request failed.
    pub fn of(error: &reqwest::Error) -> Option<&Self> {
        successors(error.source(), |error| (**error).source()).find_map(|error| error.downcast_ref())
    }
}

/// Why a request failed. Of its address only the host is named, which reqwest
/// would print in full: Trello's has the key and the token in it.
pub fn failure(error: reqwest::Error) -> String {
    let host = error.url().and_then(host_of);
    let error = error.without_url();
    // Without an address nothing was sent yet.
    let Some(host) = host else { return error.to_string() };
    if error.is_timeout() {
        format!("{host} did not answer in time")
    } else if error.is_connect() {
        format!("{host} could not be reached")
    } else {
        format!("the connection to {host} failed: {error}")
    }
}

/// The host of an address, with its port unless that is the usual one.
fn host_of(address: &Url) -> Option<String> {
    let host = address.host_str()?;
    Some(match address.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

/// Sends what is not for 127.0.0.1 to a port that nothing can listen on. The
/// name is not even looked up. Also the proxies of the computer are not used.
#[cfg(feature = "test-hosts")]
fn only_this_computer() -> reqwest::Proxy {
    reqwest::Proxy::custom(|url| (url.host_str() != Some("127.0.0.1")).then_some("http://127.0.0.1:0"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn a_host_is_named_without_anything_secret() {
        for (address, host) in [
            ("https://user:secret@git.example.com/api?token=secret#secret", "git.example.com"),
            ("https://git.example.com:443/", "git.example.com"),
            ("http://git.example.com:3000/api", "git.example.com:3000"),
            ("http://[::1]:3000/api", "[::1]:3000"),
        ] {
            assert_eq!(host_of(&Url::parse(address).unwrap()).as_deref(), Some(host));
        }
        let secret = Url::parse("https://user:secret@git.example.com:444/secret?token=secret").unwrap();
        assert_eq!(origin(&secret), "https://git.example.com:444");
    }

    #[test]
    fn another_server_is_another_scheme_host_or_port() {
        let origin = |address: &str| Url::parse(address).unwrap().origin();
        let server = origin("https://git.example.com/api");
        assert_eq!(server, origin("https://GIT.example.com:443/other"));
        for other in [
            "http://git.example.com/api",
            "https://git.example.com:444/api",
            "https://example.com/api",
            "https://git.example.com.evil.org/api",
            "https://git.example.com@evil.org/api",
        ] {
            assert_ne!(server, origin(other), "{other}");
        }
    }

    #[tokio::test]
    async fn network_errors_say_what_happened() {
        async fn error(server: TcpListener, answers: bool) -> String {
            let host = server.local_addr().unwrap();
            let request = client(Duration::from_millis(500))
                .unwrap()
                .get(format!("http://me:SECRET@{host}/SECRET?token=SECRET"))
                .send();
            let hang_up = async {
                if answers {
                    drop(server.accept().await.unwrap());
                }
                std::future::pending::<()>().await
            };
            let error = tokio::select! {
                answer = request => failure(answer.unwrap_err()),
                () = hang_up => unreachable!(),
            };
            error.replace(&host.to_string(), "HOST")
        }
        let server = || TcpListener::bind("127.0.0.1:0");
        assert_eq!(error(server().await.unwrap(), false).await, "HOST did not answer in time");
        assert_eq!(
            error(server().await.unwrap(), true).await,
            "the connection to HOST failed: error sending request"
        );
    }
}

#[cfg(all(test, feature = "test-hosts"))]
mod hosts {
    use std::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn no_test_reaches_another_address() {
        // They are there, and are not reached anyway.
        let other = TcpListener::bind("127.0.0.2:0").unwrap();
        let named = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = client(Duration::from_secs(20)).unwrap();
        for url in [
            format!("http://{}/", other.local_addr().unwrap()),
            format!("http://localhost:{}/", named.local_addr().unwrap().port()),
            "http://gitgud.invalid/".into(),
            "https://gitgud.invalid/".into(),
        ] {
            let error = client.get(&url).send().await.unwrap_err();
            assert!(error.is_connect(), "{url}: {error:?}");
            assert!(!format!("{error:?}").contains("dns"), "{url} was looked up: {error:?}");
        }
        for server in [other, named] {
            server.set_nonblocking(true).unwrap();
            assert!(server.accept().is_err(), "somebody came");
        }
    }
}
