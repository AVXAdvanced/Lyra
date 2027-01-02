//! Decrypt: `.lyra` -> age -> tar -> files on disk.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::iter;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use age::secrecy::SecretString;

use crate::Unlock;
use crate::downloaded;
use crate::error::{LyraError, Result, classify_read_error};
use crate::format;
use crate::keys::is_safe_name_char;
use crate::progress::{TrackedReader, Tracker, is_set};
use crate::strength;

/// What the folders that packages are extracted in are called, until they're done.
const STAGING_PREFIX: &str = ".lyra-";
/// Updates have folders of their own (`src/gui/install.rs`), which hold an app.
const UPDATE_PREFIX: &str = ".lyra-update-";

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
    let watch = Watch { keep_unmarked, staging: &mut |_| {}, cancel: &AtomicBool::new(false) };
    decrypt_package_watched(package, dest_dir, unlock, progress, watch)
}

/// What [`decrypt_package_watched`] asks and tells while it's working.
pub struct Watch<'a> {
    /// See [`decrypt_package_asking`].
    pub keep_unmarked: &'a mut dyn FnMut(&[PathBuf]) -> bool,
    /// Called with the temporary folder, while it's still empty. It's gone
    /// again by the time the call returns, unless the program is ended
    /// before that: then [`discard_unfinished`] removes it.
    pub staging: &'a mut dyn FnMut(&Path),
    /// Set this to true to stop from another thread. The result is then
    /// [`LyraError::Cancelled`], and nothing is left behind.
    pub cancel: &'a AtomicBool,
}

/// Like [`decrypt_package_asking`], for programs that can be closed meanwhile.
pub fn decrypt_package_watched(
    package: &Path,
    dest_dir: &Path,
    unlock: Unlock,
    progress: &mut dyn FnMut(u64, u64),
    watch: Watch,
) -> Result<DecryptReport> {
    let cancel = watch.cancel;
    match decrypt(package, dest_dir, unlock, progress, watch) {
        // whichever way it failed
        Err(_) if is_set(Some(cancel)) => Err(LyraError::Cancelled),
        result => result.map_err(safe_to_show),
    }
}

/// The most that's read to get from one entry to the next: its header and the
/// records in front of it, such as a long name. tar reads those into memory
/// whole, however long the package says they are.
const MAX_BETWEEN_ENTRIES: u64 = 1024 * 1024;

/// A reader that fails once `left` bytes have been read.
struct Metered<R> {
    inner: R,
    left: Rc<Cell<u64>>,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.left.get();
        if left == 0 && !buf.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "too much between two entries"));
        }
        let most = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..most])?;
        self.left.set(left - n as u64);
        Ok(n)
    }
}

/// Names in a package are up to whoever made it, and end up in errors. Takes
/// out what could make one pass for a message of Lyra's own.
fn safe_to_show(e: LyraError) -> LyraError {
    const LONGEST: usize = 200;
    let clean = |text: &str| -> String {
        let mut safe = text.chars().filter(|&c| is_safe_name_char(c));
        let mut shown: String = safe.by_ref().take(LONGEST - 1).collect();
        if safe.next().is_some() {
            shown.push('…');
        }
        shown
    };
    match e {
        LyraError::UnsafeEntry(name) => LyraError::UnsafeEntry(clean(&name)),
        // the system's own errors don't have names in them; tar's do
        LyraError::Io(e) if e.raw_os_error().is_none() => LyraError::Io(io::Error::new(e.kind(), clean(&e.to_string()))),
        e => e,
    }
}

/// The temporary folder a package is extracted in; deleted when dropped. Only
/// this user can look inside, so the files can't be seen (or changed) by
/// anyone else before they're complete.
struct Staging(PathBuf);

impl Staging {
    fn create(parent: &Path) -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix(STAGING_PREFIX);
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        Ok(Self(builder.tempdir_in(parent)?.keep()))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // tempfile's own clean-up stops at folders a package made read-only
        let _ = downloaded::delete_tree(&self.0);
    }
}

/// Deletes the temporary folder of an extraction that was cut short, as given
/// to [`Watch::staging`]. Not an error if it's gone already. Anything that
/// can't be such a folder is refused.
pub fn discard_unfinished(staging: &Path) -> io::Result<()> {
    let name = staging.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if !name.starts_with(STAGING_PREFIX) || name.starts_with(UPDATE_PREFIX) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match fs::symlink_metadata(staging) {
        Ok(meta) if meta.is_dir() => downloaded::delete_tree(staging),
        Ok(_) => Err(io::ErrorKind::NotADirectory.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether Windows would take `name` for a stream hidden behind a file, as in
/// `notes.txt:hidden.exe`. It doesn't show up in the folder, so it couldn't be
/// marked as downloaded, or noticed. Real names can't have a colon there.
fn names_stream(name: &str) -> bool {
    name.contains(':')
}

/// The permissions new files don't get on this system (the umask), going by
/// `folder`, which was just made.
#[cfg(unix)]
fn withheld(folder: &Path) -> io::Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(!fs::metadata(folder)?.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn withheld(_folder: &Path) -> io::Result<u32> {
    Ok(0)
}

fn decrypt(
    package: &Path,
    dest_dir: &Path,
    unlock: Unlock,
    progress: &mut dyn FnMut(u64, u64),
    watch: Watch,
) -> Result<DecryptReport> {
    if dest_dir.exists() {
        return Err(LyraError::OutputExists(dest_dir.to_path_buf()));
    }

    let file = File::open(package)?;
    let total = file.metadata()?.len();
    let mut tracker = Tracker::new(total, Some(watch.cancel), progress);
    let input = BufReader::new(TrackedReader::new(file, &mut tracker));

    let plaintext = unlock_stream(input, &unlock)?;

    let parent = match dest_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let staging = Staging::create(parent)?;
    (watch.staging)(&staging.0);
    // What becomes `dest_dir`: a folder with the usual permissions, inside the
    // private one.
    let contents = staging.0.join("files");
    fs::create_dir(&contents)?;

    let left = Rc::new(Cell::new(MAX_BETWEEN_ENTRIES));
    let mut archive = tar::Archive::new(Metered { inner: plaintext, left: left.clone() });
    archive.set_preserve_permissions(false);
    archive.set_overwrite(false);
    // The permissions are up to whoever made the package. Like tar and unzip,
    // don't let them make files that anyone on this computer can change.
    archive.set_mask(withheld(&contents)?);
    let mut report = DecryptReport::default();

    let mut entries = archive.entries().map_err(classify_read_error)?;
    loop {
        left.set(MAX_BETWEEN_ENTRIES);
        let Some(entry) = entries.next() else { break };
        if is_set(Some(watch.cancel)) {
            return Err(LyraError::Cancelled);
        }
        let mut entry = entry.map_err(classify_read_error)?;
        // a file's contents can be as long as they like
        left.set(u64::MAX);
        let name = entry.path().map_err(classify_read_error)?.display().to_string();

        // Lyra only ever writes regular files and directories. Anything else
        // (symlinks, hard links, devices) could be used to write outside the
        // destination, so reject the whole package.
        match entry.header().entry_type() {
            tar::EntryType::Regular => report.files += 1,
            tar::EntryType::Directory => report.dirs += 1,
            _ => return Err(LyraError::UnsafeEntry(name)),
        }
        if cfg!(windows) && names_stream(&name) {
            return Err(LyraError::UnsafeEntry(name));
        }
        // `unpack_in` refuses `..` components (returns false). It drops the root
        // of an absolute path, so that lands inside the staging folder too.
        if !entry.unpack_in(&contents).map_err(classify_read_error)? {
            return Err(LyraError::UnsafeEntry(name));
        }
    }

    left.set(u64::MAX);
    // tar stops at its end-of-archive marker. Drain the rest so age verifies the
    // final chunk: this is what detects a truncated or extended package.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(classify_read_error)?;

    report.unmarked = downloaded::propagate(package, &contents);
    if !report.unmarked.is_empty() && !(watch.keep_unmarked)(&report.unmarked) {
        downloaded::delete_tree(&staging.0)?;
        return Err(LyraError::Declined);
    }

    if let Err(e) = fs::rename(&contents, dest_dir) {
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
fn unlock_stream<R: BufRead>(mut input: R, unlock: &Unlock) -> Result<age::stream::StreamReader<format::Limited<R>>> {
    let version = format::read_header(&mut input)?;
    let decryptor = age::Decryptor::new_buffered(format::limit_age_header(input)?)?;
    // The header and the age stanzas must agree on how the package is locked.
    if decryptor.is_scrypt() != (version == format::VERSION_PASSWORD) {
        return Err(LyraError::Corrupted);
    }
    match (version, unlock) {
        (format::VERSION_PASSWORD, Unlock::Password(passphrase)) => {
            let identity = strength::identity(passphrase.clone());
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
