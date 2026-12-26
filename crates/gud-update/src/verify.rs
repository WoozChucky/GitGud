//! Whether a file is what the owner of the key released, and as which version.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};
use semver::Version;

/// Why a file must not be run.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("the key of GitGud cannot be read: {0}")]
    Key(String),
    #[error("{0}")]
    Signature(String),
    #[error("it does not say which version it was made for")]
    NoVersion,
    #[error("it was made for version {signed}, not for {announced}")]
    OtherVersion { signed: String, announced: String },
}

/// Checks `bytes` against a signature and a key as Tauri writes them: minisign
/// files, each in base64. The signature also has to name the version that was
/// announced. Without that, whoever can change the feed could offer an old
/// installer with a known hole as a new one.
pub fn verify(bytes: &[u8], signature: &str, public_key: &str, announced: &str) -> Result<(), Refused> {
    let key = text(public_key).map_err(Refused::Key)?;
    let key = PublicKey::decode(&key).map_err(|e| Refused::Key(e.to_string()))?;
    let signature = text(signature).map_err(Refused::Signature)?;
    let signature = Signature::decode(&signature).map_err(|e| Refused::Signature(e.to_string()))?;
    // Tauri signs a hash of the file; the older way without one is not accepted.
    key.verify(bytes, &signature, false).map_err(|e| Refused::Signature(e.to_string()))?;

    // Only to be trusted from here on: `verify` has checked the second
    // signature too, which covers the comment.
    let fields = signature.trusted_comment().split('\t');
    let signed = fields.into_iter().find_map(|field| field.strip_prefix("version:"));
    let signed = signed.ok_or(Refused::NoVersion)?;
    match (version(signed), version(announced)) {
        (Some(a), Some(b)) if a == b => Ok(()),
        _ => Err(Refused::OtherVersion { signed: signed.into(), announced: announced.into() }),
    }
}

/// Reads `1.2.3`, also with a `v` in front as in the names of tags. A long one
/// is a mistake, and would end up in messages and in the name of a file.
pub(crate) fn version(text: &str) -> Option<Version> {
    if text.len() > 50 {
        return None;
    }
    Version::parse(text.trim_start_matches('v')).ok()
}

fn text(base64: &str) -> Result<String, String> {
    let bytes = STANDARD.decode(base64.trim()).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
