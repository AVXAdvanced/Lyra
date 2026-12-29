//! Quitting while a package is being made or opened.
//!
//! A job runs on its own thread, which ends with the process, wherever it is.
//! For a decryption that would leave files behind, decrypted, in a temporary
//! folder nobody knows about. So:
//!
//! - closing the window asks first (`App::close_requested`),
//! - however Lyra quits, the job is told to stop and gets a moment to delete
//!   what it made ([`stop_job`]),
//! - and if Lyra never gets that far (a crash, a power cut), the folder is noted
//!   on disk ([`Unfinished`]), and deleted the next time Lyra starts ([`clean_up`]).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How long quitting waits for a job to clean up.
const STOP_TIMEOUT: Duration = Duration::from_secs(15);

/// The job that's running, if any: setting its flag stops it.
static JOB: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static JOB_ENDED: Condvar = Condvar::new();

fn job() -> MutexGuard<'static, Option<Arc<AtomicBool>>> {
    JOB.lock().unwrap_or_else(|e| e.into_inner())
}

/// A job, from before its thread is started until it's done. There's only
/// ever one.
pub struct Running {
    pub cancel: Arc<AtomicBool>,
}

impl Running {
    pub fn start() -> Self {
        let cancel = Arc::<AtomicBool>::default();
        *job() = Some(cancel.clone());
        Self { cancel }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        *job() = None;
        JOB_ENDED.notify_all();
    }
}

/// Whether the job that's running has been told to stop.
pub fn stopping() -> bool {
    job().as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

/// Stops the job that's running and waits until it has cleaned up. Returns
/// at once if there is none.
pub fn stop_job() {
    let running = job();
    if let Some(cancel) = running.as_ref() {
        cancel.store(true, Ordering::Relaxed);
    }
    let _ = JOB_ENDED.wait_timeout_while(running, STOP_TIMEOUT, |job| job.is_some());
}

/// Quitting from the menu or the Dock on macOS ends the process from inside
/// the event loop, without closing the window first.
#[cfg(target_os = "macos")]
pub fn stop_job_at_exit() {
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
    }
    extern "C" fn at_exit() {
        stop_job();
    }
    // SAFETY: `atexit` is in every C library and takes a function without
    // arguments; this one doesn't unwind and only uses statics.
    unsafe { atexit(at_exit) };
}

/// The temporary folders of one job, in a file of their own. The file is
/// locked for as long as it's in use, so another Lyra doesn't take the
/// folders for leftovers. It's gone when they are.
pub struct Unfinished {
    path: PathBuf,
    file: File,
    folders: Vec<PathBuf>,
}

impl Unfinished {
    /// Where the records are kept.
    pub fn folder() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("lyra").join("unfinished"))
    }

    pub fn start(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let path = folder.join(super::keys::new_id());
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&path)?;
        // where files can't be locked, `clean_up` leaves them alone
        let _ = file.try_lock();
        Ok(Self { path, file, folders: Vec::new() })
    }

    /// Adds a folder, one line of JSON each. On disk when this returns.
    pub fn add(&mut self, folder: &Path) -> io::Result<()> {
        let folder = std::path::absolute(folder)?;
        let line = serde_json::to_string(&folder)? + "\n";
        self.folders.push(folder);
        self.file.write_all(line.as_bytes())?;
        self.file.sync_all()
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let gone = |f: &PathBuf| fs::symlink_metadata(f).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        if self.folders.iter().all(gone) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Deletes the folders in the records that no running Lyra is using. What
/// can't be deleted now, such as on a disk that isn't connected, is tried
/// again next time.
pub fn clean_up(records: &Path) {
    for entry in fs::read_dir(records).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else { continue };
        if file.try_lock().is_err() {
            continue;
        }
        let mut text = String::new();
        if file.rewind().and_then(|()| file.read_to_string(&mut text)).is_err() {
            continue;
        }
        // a line that was cut short was written before anything was extracted
        let folders: Vec<PathBuf> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let mut done = true;
        for folder in &folders {
            done &= match folder.parent() {
                Some(parent) if parent.exists() => match lyra::discard_unfinished(folder) {
                    Ok(()) => true,
                    Err(e) => {
                        eprintln!("lyra: could not delete {}: {e}", folder.display());
                        false
                    }
                },
                _ => false,
            };
        }
        if done {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    /// As if Lyra had been ended: the record is let go of, but not dropped.
    fn abandon(mut record: Unfinished) {
        record.folders.push(PathBuf::from("/"));
        drop(record);
    }

    #[test]
    fn leftovers_are_deleted_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join("unfinished");
        let staging = dir.path().join(".lyra-abc123");
        fs::create_dir_all(staging.join("files")).unwrap();
        fs::write(staging.join("files/secret.txt"), "secret").unwrap();

        let mut record = Unfinished::start(&records).unwrap();
        record.add(&staging).unwrap();
        // still in use, so another Lyra leaves it alone
        clean_up(&records);
        assert!(staging.exists());

        abandon(record);
        assert_eq!(count(&records), 1);
        clean_up(&records);
        assert!(!staging.exists());
        assert_eq!(count(&records), 0);
    }

    #[test]
    fn a_finished_job_leaves_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join("unfinished");
        let mut record = Unfinished::start(&records).unwrap();
        record.add(&dir.path().join(".lyra-gone")).unwrap();
        assert_eq!(count(&records), 1);
        drop(record);
        assert_eq!(count(&records), 0);
    }

    #[test]
    fn nothing_but_temporary_folders_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join("unfinished");
        for name in ["Documents", ".lyra-update-0123"] {
            let folder = dir.path().join(name);
            fs::create_dir(&folder).unwrap();
            let mut record = Unfinished::start(&records).unwrap();
            record.add(&folder).unwrap();
            abandon(record);
            clean_up(&records);
            assert!(folder.exists(), "{name}");
        }
    }

    #[test]
    fn a_folder_on_a_missing_disk_is_kept_for_later() {
        let dir = tempfile::tempdir().unwrap();
        let records = dir.path().join("unfinished");
        let mut record = Unfinished::start(&records).unwrap();
        record.add(&dir.path().join("disk/.lyra-abc123")).unwrap();
        abandon(record);
        clean_up(&records);
        assert_eq!(count(&records), 1);
    }

    #[test]
    fn stopping_waits_for_the_job() {
        let running = Running::start();
        let cancel = running.cancel.clone();
        let cleaned = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let cleaned = cleaned.clone();
            move || {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(50));
                cleaned.store(true, Ordering::Relaxed);
                drop(running);
            }
        });
        stop_job();
        assert!(cleaned.load(Ordering::Relaxed));
        worker.join().unwrap();
        // nothing to wait for
        stop_job();
    }
}
