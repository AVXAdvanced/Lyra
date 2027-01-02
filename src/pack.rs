//! Encrypt: inputs -> tar -> age -> `.lyra`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

use age::secrecy::{ExposeSecret, SecretString};

use crate::Lock;
use crate::error::{LyraError, Result};
use crate::format;
use crate::progress::{TrackedReader, Tracker, is_set};
use crate::strength;

#[derive(Debug, Clone, Default)]
pub struct EncryptOptions {
    /// Replace `output` if it already exists.
    pub overwrite: bool,
    /// scrypt work factor (log2 N). `None` picks one that takes ~1s on this
    /// machine, which is what you want in production. Tests set it low for speed.
    pub scrypt_work_factor: Option<u8>,
    /// Set this to true to stop from another thread. The result is then
    /// [`LyraError::Cancelled`], and nothing is left behind.
    pub cancel: Option<Arc<AtomicBool>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct EncryptReport {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    /// Symlinks and special files that were not included.
    pub skipped: Vec<PathBuf>,
}

#[derive(Clone, Copy)]
enum Kind {
    Dir,
    File {
        size: u64,
        /// Which file was planned, to check that the same one is opened.
        id: FileId,
    },
}

struct PlannedEntry {
    source: PathBuf,
    /// Path inside the archive, e.g. `photos/2024/a.jpg`.
    name: PathBuf,
    kind: Kind,
}

/// What identifies a file on disk: on Unix its device and inode, on Windows
/// its creation time (to 100 ns), which std reads without opening it and
/// which a link put in its place won't share with the file it points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId(#[cfg(unix)] (u64, u64), #[cfg(windows)] u64);

impl FileId {
    fn of(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            FileId((meta.dev(), meta.ino()))
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            FileId(meta.creation_time())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = meta;
            FileId()
        }
    }

    /// The same, from the details walkdir gives, which are its own type.
    fn walked(meta: &walkdir::Metadata) -> Self {
        #[cfg(unix)]
        {
            use walkdir::os::unix::MetadataExt;
            FileId((meta.dev(), meta.ino()))
        }
        #[cfg(windows)]
        {
            use walkdir::os::windows::MetadataExt;
            FileId(meta.creation_time())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = meta;
            FileId()
        }
    }
}

/// Opens a planned file, making sure it's still the regular file that was
/// planned. Planning skips symlinks, but one could be put in a file's place
/// before it's read (by someone else who can write to the folder), and
/// opening follows it: without this check whatever it points to would be
/// packed under the planned name.
fn open_planned(source: &Path, planned: FileId) -> Result<File> {
    let file = File::open(source)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() || FileId::of(&meta) != planned {
        return Err(LyraError::InputChanged(source.to_path_buf()));
    }
    Ok(file)
}

/// Encrypt one or more files and/or folders into a single package at `output`.
///
/// Each input becomes a top-level entry in the package under its own name.
/// The output is written to a temporary file and only moved into place once it
/// is complete, so a failure never leaves a half-written package behind.
///
/// `progress` is called with `(bytes_done, bytes_total)` of plaintext read.
pub fn encrypt_paths(
    inputs: &[PathBuf],
    output: &Path,
    passphrase: SecretString,
    options: &EncryptOptions,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<EncryptReport> {
    encrypt_paths_with(inputs, output, Lock::Password(passphrase), options, progress)
}

/// Like [`encrypt_paths`], locked with a password or with keys.
pub fn encrypt_paths_with(
    inputs: &[PathBuf],
    output: &Path,
    lock: Lock,
    options: &EncryptOptions,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<EncryptReport> {
    let cancel = options.cancel.as_deref();
    match encrypt(inputs, output, lock, options, cancel, progress) {
        // whichever way it failed
        Err(_) if is_set(cancel) => Err(LyraError::Cancelled),
        result => result,
    }
}

fn encrypt(
    inputs: &[PathBuf],
    output: &Path,
    lock: Lock,
    options: &EncryptOptions,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<EncryptReport> {
    let mut recipients: Vec<Box<dyn age::Recipient>> = Vec::new();
    let version = match lock {
        Lock::Password(passphrase) => {
            if passphrase.expose_secret().is_empty() {
                return Err(LyraError::EmptyPassphrase);
            }
            recipients.push(Box::new(strength::recipient(passphrase, options.scrypt_work_factor)));
            format::VERSION_PASSWORD
        }
        Lock::Keys(keys) => {
            let mut seen = HashSet::new();
            for key in keys {
                if seen.insert(key.to_string()) {
                    recipients.push(Box::new(key.recipient().clone()));
                }
            }
            if recipients.is_empty() {
                return Err(LyraError::NoRecipients);
            }
            // it couldn't be opened again
            if recipients.len() > format::MAX_RECIPIENTS {
                return Err(LyraError::TooManyRecipients(format::MAX_RECIPIENTS));
            }
            format::VERSION_KEYS
        }
    };
    if !options.overwrite && output.exists() {
        return Err(LyraError::OutputExists(output.to_path_buf()));
    }

    let mut report = EncryptReport::default();
    let plan = plan_entries(inputs, output, &mut report)?;
    let total: u64 = plan
        .iter()
        .map(|e| match e.kind {
            Kind::File { size, .. } => size,
            Kind::Dir => 0,
        })
        .sum();
    let mut tracker = Tracker::new(total, cancel, progress);

    let out_dir = match output.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let tmp = tempfile::Builder::new()
        .prefix(".lyra-")
        .suffix(".tmp")
        .tempfile_in(out_dir)?;

    let mut file_out = BufWriter::new(tmp.as_file());
    format::write_header(&mut file_out, version)?;

    let encryptor = age::Encryptor::with_recipients(recipients.iter().map(|r| r.as_ref() as _))?;
    let age_out = encryptor.wrap_output(file_out)?;

    let mut tar = tar::Builder::new(age_out);
    for entry in &plan {
        if is_set(cancel) {
            return Err(LyraError::Cancelled);
        }
        // the file is opened first, so its details are the opened file's own
        let file = match entry.kind {
            Kind::File { id, .. } => Some(open_planned(&entry.source, id)?),
            Kind::Dir => None,
        };
        let meta = match &file {
            Some(f) => f.metadata()?,
            None => fs::symlink_metadata(&entry.source)?,
        };
        let mut header = tar::Header::new_gnu();
        header.set_mtime(
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        match (entry.kind, file) {
            (Kind::Dir, _) => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_size(0);
                tar.append_data(&mut header, &entry.name, std::io::empty())?;
                report.dirs += 1;
            }
            (Kind::File { .. }, Some(file)) => {
                // Use the size at open time; it may differ from planning if the
                // file changed in between, and tar needs the exact length.
                let size = meta.len();
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(file_mode(&meta));
                header.set_size(size);
                let mut reader = TrackedReader::new(file.take(size), &mut tracker);
                tar.append_data(&mut header, &entry.name, &mut reader)?;
                // It got shorter while it was read. tar doesn't check, and
                // nothing after this file could be read from the package.
                if reader.into_inner().limit() != 0 {
                    return Err(LyraError::InputChanged(entry.source.clone()));
                }
                report.files += 1;
                report.bytes += size;
            }
            (Kind::File { .. }, None) => unreachable!("planned files are opened above"),
        }
    }

    let age_out = tar.into_inner()?;
    let mut file_out = age_out.finish()?;
    file_out.flush()?;
    drop(file_out);
    tmp.as_file().sync_all()?;

    if options.overwrite {
        tmp.persist(output).map_err(|e| e.error)?;
    } else {
        // Atomic "create only if absent", in case something appeared meanwhile.
        tmp.persist_noclobber(output).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                LyraError::OutputExists(output.to_path_buf())
            } else {
                LyraError::Io(e.error)
            }
        })?;
    }
    Ok(report)
}

/// Walk all inputs up front so we know the total size for progress reporting
/// and can reject name collisions before writing anything.
fn plan_entries(
    inputs: &[PathBuf],
    output: &Path,
    report: &mut EncryptReport,
) -> Result<Vec<PlannedEntry>> {
    if inputs.is_empty() {
        return Err(LyraError::NoInputs);
    }
    // Never pack the package into itself (e.g. `lyra enc . --force`).
    let output_canon = fs::canonicalize(output).ok();

    let mut seen_names = HashSet::new();
    let mut plan = Vec::new();

    for input in inputs {
        let canon =
            fs::canonicalize(input).map_err(|_| LyraError::InputNotFound(input.clone()))?;
        let top_name = canon
            .file_name()
            .map(PathBuf::from)
            .ok_or_else(|| LyraError::InputNotFound(input.clone()))?;
        if !seen_names.insert(top_name.clone()) {
            return Err(LyraError::DuplicateName(top_name.display().to_string()));
        }

        for entry in crate::walk(&canon).sort_by_file_name() {
            let entry = entry.map_err(walk_error)?;
            let path = entry.path();
            if output_canon.as_deref() == Some(path) {
                continue;
            }
            let rel = path.strip_prefix(&canon).expect("walkdir yields children of root");
            // `join("")` would append a trailing slash, which tar reads as a dir.
            let name = if rel.as_os_str().is_empty() { top_name.clone() } else { top_name.join(rel) };
            let ft = entry.file_type();
            let kind = if ft.is_dir() {
                Kind::Dir
            } else if ft.is_file() {
                // not following links, like the walk itself
                let meta = entry.metadata().map_err(walk_error)?;
                Kind::File { size: meta.len(), id: FileId::walked(&meta) }
            } else {
                report.skipped.push(path.to_path_buf());
                continue;
            };
            plan.push(PlannedEntry { source: path.to_path_buf(), name, kind });
        }
    }
    Ok(plan)
}

/// walkdir's own message leaves out the cause, so this puts it back.
fn walk_error(e: walkdir::Error) -> LyraError {
    let path = e.path().map(Path::to_path_buf).unwrap_or_default();
    LyraError::Io(match e.into_io_error() {
        Some(io) => std::io::Error::new(io.kind(), format!("{}: {io}", path.display())),
        None => std::io::Error::other("filesystem loop while walking input"),
    })
}

#[cfg(unix)]
fn file_mode(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn file_mode(meta: &fs::Metadata) -> u32 {
    if meta.permissions().readonly() { 0o444 } else { 0o644 }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A file swapped for a link after planning is refused, not followed.
    #[test]
    fn a_file_replaced_by_a_link_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (planned, secret) = (dir.path().join("notes.txt"), dir.path().join("secret.txt"));
        fs::write(&planned, b"notes").unwrap();
        fs::write(&secret, b"secret").unwrap();
        let id = FileId::of(&fs::symlink_metadata(&planned).unwrap());
        assert!(open_planned(&planned, id).is_ok());

        fs::remove_file(&planned).unwrap();
        std::os::unix::fs::symlink(&secret, &planned).unwrap();
        assert!(matches!(open_planned(&planned, id), Err(LyraError::InputChanged(_))));
    }

    /// So is a different file put in its place.
    #[test]
    fn a_replaced_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let planned = dir.path().join("notes.txt");
        fs::write(&planned, b"notes").unwrap();
        let id = FileId::of(&fs::symlink_metadata(&planned).unwrap());
        let other = dir.path().join("other.txt");
        fs::write(&other, b"other").unwrap();
        fs::rename(&other, &planned).unwrap();
        assert!(matches!(open_planned(&planned, id), Err(LyraError::InputChanged(_))));
    }
}
