//! Lyra core: bundle files and folders into a single encrypted `.lyra` package,
//! locked with a password or with one or more keys.
//!
//! # Package format
//!
//! ```text
//! +--------+---------+----------------------------------------------+
//! | "LYRA" | version | age encrypted stream                         |
//! | 4 B    | 1 B     |   └─ plaintext: a tar archive of the inputs  |
//! +--------+---------+----------------------------------------------+
//! ```
//!
//! Version 1 is locked with a password (age scrypt). Version 2 is locked with
//! keys (age hybrid post-quantum ML-KEM-768 + X25519 recipients); see [`keys`].
//! The payload is the same either way.
//!
//! All cryptography is delegated to the audited [`age`] crate (ChaCha20-Poly1305
//! in 64 KiB authenticated chunks), so packages of any size are streamed and
//! never held in memory. The plaintext header only identifies the file type and
//! how it's locked; it holds nothing secret.
//!
//! This crate has no UI dependencies: the GUI is a thin frontend.

mod downloaded;
mod error;
mod format;
pub mod keys;
mod pack;
mod progress;
pub mod release;
mod strength;
mod unpack;

use std::fs::File;
use std::path::Path;

pub use age::secrecy::{ExposeSecret, SecretString};
pub use error::{LyraError, Result};
pub use keys::{KeyBundle, PublicKey, SecretKey, is_safe_name_char};
pub use pack::{EncryptOptions, EncryptReport, encrypt_paths, encrypt_paths_with};
pub use unpack::{
    DecryptReport, Watch, check_unlock, decrypt_package, decrypt_package_asking, decrypt_package_watched,
    decrypt_package_with, discard_unfinished,
};

/// Walks `root` without following links. Each folder being walked is kept
/// open, so one replaced by a link meanwhile isn't followed. The limit keeps
/// very deep trees from running out of open files (macOS allows 256); past
/// it, the outermost folders are closed and found by path again.
pub(crate) fn walk(root: &Path) -> walkdir::WalkDir {
    walkdir::WalkDir::new(root).follow_links(false).max_open(64)
}

/// File extension for Lyra packages (without the dot).
pub const EXTENSION: &str = "lyra";

/// How a new package is locked.
pub enum Lock {
    Password(SecretString),
    /// Anyone holding the secret half of one of these keys can open it.
    Keys(Vec<PublicKey>),
}

/// What to try when opening a package.
pub enum Unlock {
    Password(SecretString),
    /// Every key that might open it; the right one is found automatically.
    Keys(Vec<SecretKey>),
}

/// How an existing package is locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageKind {
    Password,
    Keys,
}

/// Reads only the package header, to find out whether it needs a password
/// or a key. Nothing is decrypted.
pub fn package_kind(package: &Path) -> Result<PackageKind> {
    let mut file = File::open(package)?;
    match format::read_header(&mut file)? {
        format::VERSION_KEYS => Ok(PackageKind::Keys),
        _ => Ok(PackageKind::Password),
    }
}
