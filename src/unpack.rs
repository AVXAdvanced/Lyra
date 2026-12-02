//! Decrypt: `.lyra` -> age -> tar -> files on disk.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::iter;
use std::path::Path;

use age::secrecy::SecretString;

use crate::Unlock;
use crate::error::{LyraError, Result, classify_read_error};
use crate::format;
use crate::progress::{TrackedReader, Tracker};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DecryptReport {
    pub files: u64,
    pub dirs: u64,
}

/// Decrypt `package` and extract its contents into `dest_dir`, which must not
/// already exist.
///
/// Extraction happens in a temporary sibling directory that is renamed to
/// `dest_dir` only after the whole package has been authenticated, so a wrong
/// password, tampering or truncation never leaves partial output behind.
///
/// `progress` is called with `(bytes_done, bytes_total)` of the package read.
pub fn decrypt_package(
    package: &Path,
    dest_dir: &Path,
    passphrase: SecretString,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DecryptReport> {
    decrypt_package_with(package, dest_dir, Unlock::Password(passphrase), progress)
}

/// Like [`decrypt_package`], for packages locked with a password or with keys.
/// Asking for the wrong kind gives [`LyraError::NeedsKey`] or
/// [`LyraError::NeedsPassword`] before anything is decrypted.
pub fn decrypt_package_with(
    package: &Path,
    dest_dir: &Path,
    unlock: Unlock,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DecryptReport> {
    if dest_dir.exists() {
        return Err(LyraError::OutputExists(dest_dir.to_path_buf()));
    }

    let file = File::open(package)?;
    let total = file.metadata()?.len();
    let mut tracker = Tracker::new(total, progress);
    let mut input = BufReader::new(TrackedReader::new(file, &mut tracker));

    let version = format::read_header(&mut input)?;
    let decryptor = age::Decryptor::new_buffered(input)?;
    // The header and the age stanzas must agree on how the package is locked.
    let plaintext = match (version, unlock) {
        (format::VERSION_PASSWORD, _) | (format::VERSION_KEYS, _)
            if decryptor.is_scrypt() != (version == format::VERSION_PASSWORD) =>
        {
            return Err(LyraError::Corrupted);
        }
        (format::VERSION_PASSWORD, Unlock::Password(passphrase)) => {
            let identity = age::scrypt::Identity::new(passphrase);
            decryptor.decrypt(iter::once(&identity as _))?
        }
        (format::VERSION_PASSWORD, Unlock::Keys(_)) => return Err(LyraError::NeedsPassword),
        (_, Unlock::Password(_)) => return Err(LyraError::NeedsKey),
        (_, Unlock::Keys(keys)) => {
            let identities = keys.iter().map(|k| k.identity() as &dyn age::Identity);
            decryptor.decrypt(identities).map_err(|e| match e {
                age::DecryptError::NoMatchingKeys => LyraError::NoMatchingKey,
                other => other.into(),
            })?
        }
    };

    let parent = match dest_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let staging = tempfile::Builder::new().prefix(".lyra-").tempdir_in(parent)?;

    let mut archive = tar::Archive::new(plaintext);
    archive.set_preserve_permissions(false);
    archive.set_overwrite(false);
    let mut report = DecryptReport::default();

    for entry in archive.entries().map_err(classify_read_error)? {
        let mut entry = entry.map_err(classify_read_error)?;
        let name = entry.path().map_err(classify_read_error)?.display().to_string();

        // Lyra only ever writes regular files and directories. Anything else
        // (symlinks, hard links, devices) could be used to write outside the
        // destination, so reject the whole package.
        match entry.header().entry_type() {
            tar::EntryType::Regular => report.files += 1,
            tar::EntryType::Directory => report.dirs += 1,
            _ => return Err(LyraError::UnsafeEntry(name)),
        }
        // `unpack_in` refuses absolute paths and `..` components (returns false).
        if !entry.unpack_in(staging.path()).map_err(classify_read_error)? {
            return Err(LyraError::UnsafeEntry(name));
        }
    }

    // tar stops at its end-of-archive marker. Drain the rest so age verifies the
    // final chunk: this is what detects a truncated or extended package.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(classify_read_error)?;

    let staged = staging.keep();
    if let Err(e) = fs::rename(&staged, dest_dir) {
        let _ = fs::remove_dir_all(&staged);
        return Err(if dest_dir.exists() {
            LyraError::OutputExists(dest_dir.to_path_buf())
        } else {
            LyraError::Io(e)
        });
    }
    Ok(report)
}
