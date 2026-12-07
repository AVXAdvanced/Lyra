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

mod error;
mod format;
pub mod keys;
mod pack;
mod progress;
pub mod release;
mod unpack;

use std::fs::File;
use std::path::Path;

pub use age::secrecy::{ExposeSecret, SecretString};
pub use error::{LyraError, Result};
pub use keys::{KeyBundle, PublicKey, SecretKey, is_safe_name_char};
pub use pack::{EncryptOptions, EncryptReport, encrypt_paths, encrypt_paths_with};
pub use unpack::{DecryptReport, check_unlock, decrypt_package, decrypt_package_with};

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
