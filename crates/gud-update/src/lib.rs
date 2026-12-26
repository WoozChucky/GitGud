//! Updates from GitHub Releases, for every interface of GitGud: looks for a
//! newer version, downloads its installer, verifies it and starts it.
//!
//! The release workflow signs every installer. Nothing is started unless the
//! signature matches the key in `tauri.conf.json` and was made for the version
//! the feed announces.

mod feed;
mod install;
#[cfg(feature = "test-feed")]
pub mod testing;
mod verify;

use std::time::Duration;

use semver::Version;

pub use feed::Offer;
pub use install::{remove_leftovers, Ready};
pub use verify::{verify, Refused};

/// Where the newest release is announced.
pub const FEED: &str = env!("GUD_UPDATE_FEED");
/// The public half of the key that signs releases, as in `tauri.conf.json`.
pub const PUBLIC_KEY: &str = env!("GUD_UPDATE_KEY");

/// Looks for newer versions than the running one.
pub struct Updater {
    current: Version,
    feed: String,
    public_key: String,
    /// How long a server may stay silent.
    patience: Duration,
    /// The most bytes an installer may have.
    largest: u64,
}

impl Updater {
    /// `version` is the running one, `CARGO_PKG_VERSION` of the program.
    pub fn new(version: &str) -> Self {
        Self {
            current: Version::parse(version).expect("Cargo only accepts versions like this"),
            feed: FEED.into(),
            public_key: PUBLIC_KEY.into(),
            patience: Duration::from_secs(30),
            largest: 500 << 20,
        }
    }

    /// With a feed and a key made for a test.
    #[cfg(feature = "test-feed")]
    pub fn with_feed(self, feed: &str, public_key: &str) -> Self {
        Self { feed: feed.into(), public_key: public_key.into(), ..self }
    }

    #[cfg(feature = "test-feed")]
    pub fn with_limits(self, patience: Duration, largest: u64) -> Self {
        Self { patience, largest, ..self }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("No GitGud release with updates has been published yet.")]
    NotPublished,
    #[error("The update server could not be reached: {0}")]
    Unreachable(String),
    #[error("The update server sent something GitGud does not understand: {0}")]
    Unreadable(String),
    #[error("The newest release has no installer for this computer.")]
    NoInstaller,
    #[error("The update was refused, because it would not come over a secure connection.")]
    Insecure,
    #[error("The download was given up, because nothing arrived any more.")]
    Stalled,
    #[error("The download was interrupted: {0}")]
    Interrupted(String),
    #[error("The update was refused, because it is larger than an installer can be.")]
    TooLarge,
    #[error("The update was refused, because it is not a program.")]
    NoProgram,
    #[error("The update was refused, because its signature is not valid: {0}")]
    Refused(#[from] Refused),
    #[error("The installer could not be saved: {0}")]
    NotSaved(std::io::Error),
    /// Also when a policy or a virus scanner is against it.
    #[error("The installer could not be started: {0}")]
    NotStarted(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests of the download set their own, to be quick.
    #[test]
    fn a_silent_server_and_an_endless_file_have_limits() {
        let updater = Updater::new("1.5.0");
        assert_eq!((updater.patience.as_secs(), updater.largest), (30, 500 * 1024 * 1024));
    }
}
