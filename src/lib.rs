//! Lyra core: bundle files and folders into a single passphrase-encrypted `.lyra` package.
//!
//! # Package format (v1)
//!
//! ```text
//! +--------+---------+----------------------------------------------+
//! | "LYRA" | version | age (scrypt passphrase) encrypted stream     |
//! | 4 B    | 1 B     |   └─ plaintext: a tar archive of the inputs  |
//! +--------+---------+----------------------------------------------+
//! ```
//!
//! All cryptography is delegated to the audited [`age`] crate (scrypt for the
//! passphrase, ChaCha20-Poly1305 in 64 KiB authenticated chunks), so packages of
//! any size are streamed and never held in memory. The plaintext header only
//! identifies the file type and lets the format evolve; it holds nothing secret.
//!
//! This crate has no UI dependencies: the CLI and the GUI are both thin frontends.

mod error;
mod format;
mod pack;
mod progress;
mod unpack;

pub use age::secrecy::{ExposeSecret, SecretString};
pub use error::{LyraError, Result};
pub use pack::{EncryptOptions, EncryptReport, encrypt_paths};
pub use unpack::{DecryptReport, decrypt_package};

/// File extension for Lyra packages (without the dot).
pub const EXTENSION: &str = "lyra";
