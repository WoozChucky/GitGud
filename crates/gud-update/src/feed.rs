//! Asks the feed for a newer version and downloads its installer.

use std::collections::HashMap;
use std::error::Error;
use std::iter::successors;
use std::time::Duration;

use reqwest::header::ACCEPT;
use reqwest::{redirect, Client, Response, StatusCode, Url};
use serde::Deserialize;

use crate::verify::{verify, version};
use crate::{Ready, UpdateError, Updater};

/// The entries for this computer; the first one there is counts. Installed
/// copies up to 0.1.4 look for the same.
const PLATFORMS: [&str; 2] = ["windows-x86_64-nsis", "windows-x86_64"];
/// How long the whole feed may take, and how long connecting to a server.
const FEED_TIME: Duration = Duration::from_secs(15);
/// Far more than a feed has.
const LARGEST_FEED: u64 = 1 << 20;
const TOO_LATE: &str = "it did not answer in time";

/// A version newer than the running one.
#[derive(Debug, Clone)]
pub struct Offer {
    /// Without a `v` in front.
    pub version: String,
    pub notes: Option<String>,
    /// As the feed has it.
    pub date: Option<String>,
    url: String,
    signature: String,
}

/// `latest.json`. Its other fields do not matter here.
#[derive(Deserialize)]
struct Release {
    #[serde(alias = "name")]
    version: String,
    notes: Option<String>,
    pub_date: Option<String>,
    #[serde(default)]
    platforms: HashMap<String, Platform>,
}

#[derive(Deserialize)]
struct Platform {
    url: String,
    signature: String,
}

impl Updater {
    /// The newest release, when it is newer than the running version.
    pub async fn check(&self) -> Result<Option<Offer>, UpdateError> {
        let response = self.get(&self.feed, "application/json", Some(FEED_TIME)).await?;
        match response.status() {
            StatusCode::NO_CONTENT => return Ok(None),
            StatusCode::NOT_FOUND => return Err(UpdateError::NotPublished),
            status => succeeded(status)?,
        }
        let json = body(response, LARGEST_FEED, |_, _| {}).await.map_err(|error| match error {
            UpdateError::TooLarge => unreadable("it is far too long"),
            UpdateError::Stalled => UpdateError::Unreachable(TOO_LATE.into()),
            UpdateError::Interrupted(reason) => UpdateError::Unreachable(reason),
            error => error,
        })?;
        let Release { version: newest, notes, pub_date: date, mut platforms } =
            serde_json::from_slice(&json).map_err(unreadable)?;
        let newest =
            version(&newest).ok_or_else(|| unreadable(format!("this is not a version: {newest:?}")))?;
        if newest <= self.current {
            return Ok(None);
        }
        let Platform { url, signature } =
            PLATFORMS.iter().find_map(|name| platforms.remove(*name)).ok_or(UpdateError::NoInstaller)?;
        Ok(Some(Offer { version: newest.to_string(), notes, date, url, signature }))
    }

    /// Downloads and verifies the installer. `progress` gets the bytes so far
    /// and all of them, if the server says how many there are.
    pub async fn download(
        &self,
        offer: &Offer,
        progress: impl FnMut(u64, Option<u64>) + Send,
    ) -> Result<Ready, UpdateError> {
        let response = self.get(&offer.url, "application/octet-stream", None).await?;
        succeeded(response.status())?;
        let bytes = body(response, self.largest, progress).await?;
        // Before the signature: a page of the network one has to sign in to
        // is no attack.
        if !bytes.starts_with(b"MZ") {
            return Err(UpdateError::NoProgram);
        }
        verify(&bytes, &offer.signature, &self.public_key, &offer.version)?;
        Ok(Ready::new(&offer.version, bytes))
    }

    async fn get(&self, url: &str, accept: &str, limit: Option<Duration>) -> Result<Response, UpdateError> {
        let url = Url::parse(url).map_err(unreadable)?;
        if !is_secure(&url, TEST) {
            return Err(UpdateError::Insecure);
        }
        // A new one each time, because GitGud runs for days and the proxy may
        // change meanwhile.
        // Not the client of `gud-http`: GitHub sends downloads on to another
        // server, and there is no secret in these requests.
        let client = Client::builder()
            .user_agent("GitGud") // which version is nobody's business
            .connect_timeout(FEED_TIME)
            .read_timeout(self.patience)
            .redirect(redirect::Policy::custom(|attempt| {
                if is_secure(attempt.url(), TEST) {
                    redirect::Policy::default().redirect(attempt)
                } else {
                    attempt.error(Insecure)
                }
            }))
            .build()
            .map_err(|e| UpdateError::Unreachable(reason(e)))?;
        let request = client.get(url).header(ACCEPT, accept);
        let request = match limit {
            Some(limit) => request.timeout(limit),
            None => request,
        };
        request.send().await.map_err(|error| {
            if causes(&error).any(|cause| cause.is::<Insecure>()) {
                UpdateError::Insecure
            } else if error.is_timeout() {
                UpdateError::Unreachable(TOO_LATE.into())
            } else {
                UpdateError::Unreachable(reason(error))
            }
        })
    }
}

/// Whether a feed on this computer may do without https.
const TEST: bool = cfg!(feature = "test-feed");

/// The signature protects the installer, but only https hides from others that
/// somebody runs GitGud, and keeps them from holding updates back.
fn is_secure(url: &Url, test: bool) -> bool {
    url.scheme() == "https" || (test && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"))
}

/// The reason may quote the feed, which can be long.
fn unreadable(reason: impl ToString) -> UpdateError {
    let reason = reason.to_string();
    match reason.char_indices().nth(150) {
        Some((end, _)) => UpdateError::Unreadable(format!("{}…", &reason[..end])),
        None => UpdateError::Unreadable(reason),
    }
}

#[derive(Debug, thiserror::Error)]
#[error("a redirect to an address without https")]
struct Insecure;

fn succeeded(status: StatusCode) -> Result<(), UpdateError> {
    if status.is_success() {
        Ok(())
    } else {
        Err(UpdateError::Unreachable(format!("it answered {status}")))
    }
}

/// Reads the whole answer, but no more than `limit`, whatever was announced.
async fn body(
    mut response: Response,
    limit: u64,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<Vec<u8>, UpdateError> {
    let total = response.content_length();
    if total.is_some_and(|total| total > limit) {
        return Err(UpdateError::TooLarge);
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            Ok(None) => return Ok(bytes),
            Err(e) if e.is_timeout() => return Err(UpdateError::Stalled),
            Err(e) => return Err(UpdateError::Interrupted(reason(e))),
        }
        let received = bytes.len() as u64;
        if received > limit {
            return Err(UpdateError::TooLarge);
        }
        progress(received, total);
    }
}

fn causes<'a>(error: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    successors(Some(error), |&error| error.source())
}

/// With its causes, because the first text alone only says that sending
/// failed. Without the address: GitHub's are long and let whoever has them
/// download for a while.
fn reason(error: reqwest::Error) -> String {
    let error = error.without_url();
    causes(&error).map(ToString::to_string).collect::<Vec<_>>().join(": ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_only_accepts_https() {
        let secure = |url: &str, test| is_secure(&Url::parse(url).unwrap(), test);
        for test in [false, true] {
            assert!(secure("https://github.com/a/b", test));
            assert!(!secure("http://github.com/a/b", test));
            assert!(!secure("http://127.0.0.1.example.com/", test));
            assert!(!secure("ftp://127.0.0.1/", test));
        }
        assert!(secure("http://127.0.0.1:8765/latest.json", true));
        assert!(!secure("http://127.0.0.1:8765/latest.json", false));
    }
}
