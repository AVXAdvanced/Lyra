//! The small plaintext header in front of the age stream.

use std::io::{self, Read, Write};

use crate::error::{LyraError, Result};

pub(crate) const MAGIC: &[u8; 4] = b"LYRA";
pub(crate) const VERSION: u8 = 1;

pub(crate) fn write_header(w: &mut impl Write) -> io::Result<()> {
    w.write_all(MAGIC)?;
    w.write_all(&[VERSION])
}

pub(crate) fn read_header(r: &mut impl Read) -> Result<()> {
    let mut buf = [0u8; 5];
    r.read_exact(&mut buf).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => LyraError::NotAPackage,
        _ => LyraError::Io(e),
    })?;
    if &buf[..4] != MAGIC {
        return Err(LyraError::NotAPackage);
    }
    match buf[4] {
        VERSION => Ok(()),
        v => Err(LyraError::UnsupportedVersion(v)),
    }
}
