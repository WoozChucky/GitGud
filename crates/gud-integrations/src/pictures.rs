//! Small pictures of people, such as those of Gravatar.

use std::sync::OnceLock;
use std::time::Duration;

use crate::IntegrationsError;

const TIMEOUT: Duration = Duration::from_secs(15);
/// More than any picture of this size needs.
const LARGEST: usize = 256 * 1024;

/// The bytes of a picture, or None when there is none at this address. One that
/// is too large to be such a picture counts as an error.
pub async fn picture(url: &str) -> Result<Option<Vec<u8>>, IntegrationsError> {
    // One connection for all of them.
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let client = match CLIENT.get() {
        Some(client) => client,
        None => {
            let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
            CLIENT.get_or_init(|| client)
        }
    };
    let mut answer = client.get(url).send().await?;
    match answer.status() {
        reqwest::StatusCode::NOT_FOUND => return Ok(None),
        status if !status.is_success() => {
            return Err(IntegrationsError::Http { status: status.as_u16(), body: String::new() })
        }
        _ => {}
    }
    let mut bytes = Vec::new();
    while let Some(part) = answer.chunk().await? {
        if bytes.len() + part.len() > LARGEST {
            return Err(IntegrationsError::BadResponse("the picture is too large".into()));
        }
        bytes.extend_from_slice(&part);
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::*;

    /// Asks a server that gives this answer to anything.
    async fn asked(status: &str, body: &[u8]) -> Result<Option<Vec<u8>>, IntegrationsError> {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let head =
            format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
        let answer = [head.as_bytes(), body].concat();
        let serve = tokio::spawn(async move {
            let (mut stream, _) = server.accept().await.unwrap();
            let _ = stream.read(&mut [0; 4096]).await.unwrap();
            let _ = stream.write_all(&answer).await; // it may have been enough before the end
        });
        let picture = picture(&url).await;
        serve.await.unwrap();
        picture
    }

    #[tokio::test]
    async fn a_picture_is_there_or_not_or_too_large() {
        assert_eq!(asked("200 OK", b"picture").await.unwrap().unwrap(), b"picture");
        assert!(asked("404 Not Found", b"").await.unwrap().is_none());
        assert!(matches!(asked("500 No", b"").await, Err(IntegrationsError::Http { status: 500, .. })));
        assert!(asked("200 OK", &vec![0; LARGEST]).await.unwrap().is_some());
        assert!(asked("200 OK", &vec![0; LARGEST + 1]).await.is_err());
    }
}
