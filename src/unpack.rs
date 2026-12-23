//! Decrypt: `.lyra` -> age -> tar -> files on disk.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::iter;
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;

use crate::Unlock;
use crate::downloaded;
use crate::error::{LyraError, Result, classify_read_error};
use crate::format;
use crate::progress::{TrackedReader, Tracker};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DecryptReport {
    pub files: u64,
    pub dirs: u64,
    /// The package was downloaded from the internet, but these files and
    /// folders (relative to the destination) couldn't be marked as downloaded
    /// too, so the system may open them without its usual checks.
    pub unmarked: Vec<PathBuf>,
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
    decrypt_package_asking(package, dest_dir, unlock, progress, &mut |_| true)
}

/// Like [`decrypt_package_with`], but calls `keep_unmarked` if there's anything
/// to list in [`DecryptReport::unmarked`], before `dest_dir` exists. If it
/// returns false, everything extracted is deleted and the result is
/// [`LyraError::Declined`].
pub fn decrypt_package_asking(
    package: &Path,
    dest_dir: &Path,
    unlock: Unlock,
    progress: &mut dyn FnMut(u64, u64),
    keep_unmarked: &mut dyn FnMut(&[PathBuf]) -> bool,
) -> Result<DecryptReport> {
    if dest_dir.exists() {
        return Err(LyraError::OutputExists(dest_dir.to_path_buf()));
    }

    let file = File::open(package)?;
    let total = file.metadata()?.len();
    let mut tracker = Tracker::new(total, progress);
    let input = BufReader::new(TrackedReader::new(file, &mut tracker));

    let plaintext = unlock_stream(input, &unlock)?;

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
        // `unpack_in` refuses `..` components (returns false). It drops the root
        // of an absolute path, so that lands inside the staging folder too.
        if !entry.unpack_in(staging.path()).map_err(classify_read_error)? {
            return Err(LyraError::UnsafeEntry(name));
        }
    }

    // tar stops at its end-of-archive marker. Drain the rest so age verifies the
    // final chunk: this is what detects a truncated or extended package.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(classify_read_error)?;

    report.unmarked = downloaded::propagate(package, staging.path());
    if !report.unmarked.is_empty() && !keep_unmarked(&report.unmarked) {
        downloaded::delete_tree(&staging.keep())?;
        return Err(LyraError::Declined);
    }

    let staged = staging.keep();
    if let Err(e) = fs::rename(&staged, dest_dir) {
        let _ = downloaded::delete_tree(&staged);
        return Err(if dest_dir.exists() {
            LyraError::OutputExists(dest_dir.to_path_buf())
        } else {
            LyraError::Io(e)
        });
    }
    Ok(report)
}

/// Finds out whether `unlock` opens `package`, without decrypting its
/// contents: only the small key that locks them is unwrapped. With a password
/// this still costs one full key derivation (about a second).
///
/// Gives [`LyraError::WrongPassphrase`] or [`LyraError::NoMatchingKey`] when it
/// doesn't, and the same errors as [`decrypt_package_with`] for a package of
/// the other kind or one that isn't a package at all.
pub fn check_unlock(package: &Path, unlock: &Unlock) -> Result<()> {
    let input = BufReader::new(File::open(package)?);
    unlock_stream(input, unlock).map(drop)
}

/// Reads the header and unwraps the package's key: what's left of `input`
/// is the decrypted (and still to be authenticated) tar stream.
fn unlock_stream<R: BufRead>(mut input: R, unlock: &Unlock) -> Result<age::stream::StreamReader<R>> {
    let version = format::read_header(&mut input)?;
    let decryptor = age::Decryptor::new_buffered(input)?;
    // The header and the age stanzas must agree on how the package is locked.
    if decryptor.is_scrypt() != (version == format::VERSION_PASSWORD) {
        return Err(LyraError::Corrupted);
    }
    match (version, unlock) {
        (format::VERSION_PASSWORD, Unlock::Password(passphrase)) => {
            let identity = age::scrypt::Identity::new(passphrase.clone());
            Ok(decryptor.decrypt(iter::once(&identity as _))?)
        }
        (format::VERSION_PASSWORD, Unlock::Keys(_)) => Err(LyraError::NeedsPassword),
        (_, Unlock::Password(_)) => Err(LyraError::NeedsKey),
        (_, Unlock::Keys(keys)) => {
            let identities = keys.iter().map(|k| k.identity() as &dyn age::Identity);
            decryptor.decrypt(identities).map_err(|e| match e {
                age::DecryptError::NoMatchingKeys => LyraError::NoMatchingKey,
                other => other.into(),
            })
        }
    }
}
