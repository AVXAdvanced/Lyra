//! Encrypt: inputs -> tar -> age -> `.lyra`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use age::secrecy::{ExposeSecret, SecretString};
use walkdir::WalkDir;

use crate::Lock;
use crate::error::{LyraError, Result};
use crate::format;
use crate::progress::{TrackedReader, Tracker};

#[derive(Debug, Clone, Default)]
pub struct EncryptOptions {
    /// Replace `output` if it already exists.
    pub overwrite: bool,
    /// scrypt work factor (log2 N). `None` lets age pick one that takes ~1s on this
    /// machine, which is what you want in production. Tests set it low for speed.
    pub scrypt_work_factor: Option<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct EncryptReport {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    /// Symlinks and special files that were not included.
    pub skipped: Vec<PathBuf>,
}

enum Kind {
    Dir,
    File { size: u64 },
}

struct PlannedEntry {
    source: PathBuf,
    /// Path inside the archive, e.g. `photos/2024/a.jpg`.
    name: PathBuf,
    kind: Kind,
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
    let mut recipients: Vec<Box<dyn age::Recipient>> = Vec::new();
    let version = match lock {
        Lock::Password(passphrase) => {
            if passphrase.expose_secret().is_empty() {
                return Err(LyraError::EmptyPassphrase);
            }
            let mut recipient = age::scrypt::Recipient::new(passphrase);
            if let Some(log_n) = options.scrypt_work_factor {
                recipient.set_work_factor(log_n);
            }
            recipients.push(Box::new(recipient));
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
            Kind::File { size } => size,
            Kind::Dir => 0,
        })
        .sum();
    let mut tracker = Tracker::new(total, progress);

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
        let meta = fs::metadata(&entry.source)?;
        let mut header = tar::Header::new_gnu();
        header.set_mtime(
            meta.modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        match entry.kind {
            Kind::Dir => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                header.set_size(0);
                tar.append_data(&mut header, &entry.name, std::io::empty())?;
                report.dirs += 1;
            }
            Kind::File { .. } => {
                // Use the size at open time; it may differ from planning if the
                // file changed in between, and tar needs the exact length.
                let file = File::open(&entry.source)?;
                let size = file.metadata()?.len();
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(file_mode(&meta));
                header.set_size(size);
                let reader = TrackedReader::new(std::io::Read::take(file, size), &mut tracker);
                tar.append_data(&mut header, &entry.name, reader)?;
                report.files += 1;
                report.bytes += size;
            }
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

        for entry in WalkDir::new(&canon).follow_links(false).sort_by_file_name() {
            let entry = entry.map_err(|e| {
                LyraError::Io(e.into_io_error().unwrap_or_else(|| {
                    std::io::Error::other("filesystem loop while walking input")
                }))
            })?;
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
                Kind::File { size: entry.metadata().map_err(std::io::Error::from)?.len() }
            } else {
                report.skipped.push(path.to_path_buf());
                continue;
            };
            plan.push(PlannedEntry { source: path.to_path_buf(), name, kind });
        }
    }
    Ok(plan)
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
