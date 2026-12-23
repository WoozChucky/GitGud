//! Repository discovery: scan configured roots for git repositories.

pub mod discover;

pub use discover::{discover, discover_near, RepoInfo};
