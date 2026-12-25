//! What every request goes out with.

use std::time::Duration;

/// The only way to a client in this crate: `clippy.toml` refuses the others,
/// so that no test can reach a real server.
#[allow(clippy::disallowed_methods)] // here they are allowed
pub(crate) fn client(timeout: Duration) -> reqwest::Result<reqwest::Client> {
    let builder = reqwest::Client::builder().timeout(timeout);
    #[cfg(feature = "test-hosts")]
    let builder = builder.proxy(only_this_computer());
    builder.build()
}

/// Sends what is not for 127.0.0.1 to a port that nothing can listen on. The
/// name is not even looked up. Also the proxies of the computer are not used.
#[cfg(feature = "test-hosts")]
fn only_this_computer() -> reqwest::Proxy {
    reqwest::Proxy::custom(|url| (url.host_str() != Some("127.0.0.1")).then_some("http://127.0.0.1:0"))
}

#[cfg(all(test, feature = "test-hosts"))]
mod tests {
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
