//! The small plaintext header in front of the age stream.

use std::io::{self, BufRead, Chain, Cursor, Read, Write};

use crate::error::{LyraError, Result};

pub(crate) const MAGIC: &[u8; 4] = b"LYRA";
/// Locked with a password (age scrypt).
pub(crate) const VERSION_PASSWORD: u8 = 1;
/// Locked with one or more keys (age post-quantum hybrid recipients).
pub(crate) const VERSION_KEYS: u8 = 2;

/// The most keys a package can be locked with, so that the age header stays
/// within the limits below.
pub(crate) const MAX_RECIPIENTS: usize = 500;
/// The longest age header that's read. Each key takes up two lines and about
/// 1.6 KB, and age adds a few lines of its own.
const MAX_HEADER_LINES: usize = 2 * MAX_RECIPIENTS + 100;
const MAX_HEADER_BYTES: u64 = 1024 * 1024;

/// `R`, with the age header that was already read from it put back in front.
pub(crate) type Limited<R> = Chain<Cursor<Vec<u8>>, R>;

/// Makes sure the age header at the start of `input` isn't absurdly long.
///
/// age itself has no limit, and starts over with each line it reads: a header
/// of 64 KB made of very short lines keeps it busy for most of a minute, and
/// one without any line breaks is read into memory whole. Nothing in it has
/// been authenticated at that point, so anyone can make such a file.
pub(crate) fn limit_age_header<R: BufRead>(mut input: R) -> Result<Limited<R>> {
    let mut header = Vec::new();
    for _ in 0..MAX_HEADER_LINES {
        let start = header.len();
        let left = MAX_HEADER_BYTES - start as u64;
        input.by_ref().take(left).read_until(b'\n', &mut header)?;
        let line = &header[start..];
        // The last line of a header starts like this, and no other can. If the
        // file ends before that, age says what's wrong with it.
        if line.starts_with(b"---") || (line.last() != Some(&b'\n') && (line.len() as u64) < left) {
            return Ok(Cursor::new(header).chain(input));
        }
    }
    Err(LyraError::Corrupted)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn read_back(data: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        limit_age_header(data)?.read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn nothing_is_lost_or_changed() {
        for data in [&b"age-encryption.org/v1\n-> a b\n\n--- mac\nbinary\n\0\xff"[..], b"", b"cut sho", b"cut\nshort\n"] {
            assert_eq!(read_back(data).unwrap(), data);
        }
    }

    #[test]
    fn endless_headers_are_refused() {
        let lines = b"-> a b\n\n".repeat(MAX_HEADER_LINES);
        assert!(matches!(read_back(&lines), Err(LyraError::Corrupted)));
        let one_line = vec![b'a'; 2 * MAX_HEADER_BYTES as usize];
        assert!(matches!(read_back(&one_line), Err(LyraError::Corrupted)));
    }
}
