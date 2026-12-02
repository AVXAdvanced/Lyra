//! The small plaintext header in front of the age stream.

use std::io::{self, Read, Write};

use crate::error::{LyraError, Result};

pub(crate) const MAGIC: &[u8; 4] = b"LYRA";
/// Locked with a password (age scrypt).
pub(crate) const VERSION_PASSWORD: u8 = 1;
/// Locked with one or more keys (age post-quantum hybrid recipients).
pub(crate) const VERSION_KEYS: u8 = 2;

pub(crate) fn write_header(w: &mut impl Write, version: u8) -> io::Result<()> {
    w.write_all(MAGIC)?;
    w.write_all(&[version])
}

/// Reads the header and returns its format version.
pub(crate) fn read_header(r: &mut impl Read) -> Result<u8> {
    let mut buf = [0u8; 5];
    r.read_exact(&mut buf).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => LyraError::NotAPackage,
        _ => LyraError::Io(e),
    })?;
    if &buf[..4] != MAGIC {
        return Err(LyraError::NotAPackage);
    }
    match buf[4] {
        v @ (VERSION_PASSWORD | VERSION_KEYS) => Ok(v),
        v => Err(LyraError::UnsupportedVersion(v)),
    }
}
