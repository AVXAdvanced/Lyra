//! The list of packages made with Lyra.
//!
//! What's kept for each package: where the `.lyra` file is, when it was made,
//! its size, how much went into it and, if the user allows it, the names of
//! the top-level files and folders inside. Never a password, never anything
//! from inside a file, and never where the original files were.
//!
//! The whole list is encrypted with age (X25519) before it touches the disk.
//! Its private key lives in the operating system's credential store
//! (Keychain, Credential Manager, Secret Service), not next to the file, so a
//! copied or backed-up history file is unreadable on its own. If the credential
//! store can't be used, no history is kept: there is no plaintext fallback.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use age::secrecy::ExposeSecret;
use age::x25519;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const KEYCHAIN_SERVICE: &str = "Lyra";
const KEYCHAIN_ACCOUNT: &str = "history-key";
/// Past this the oldest entries are dropped, so the file stays small.
const MAX_RECORDS: usize = 1000;
const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: u64,
    pub package: PathBuf,
    /// Unix seconds.
    pub created: i64,
    /// Size of the `.lyra` file.
    pub size: u64,
    /// Top-level files and folders that went in.
    pub item_count: usize,
    /// Every file inside, counting the contents of folders.
    pub files: u64,
    /// Bytes before encryption.
    pub bytes: u64,
    /// Names of the top-level items. Empty when names aren't remembered.
    #[serde(default)]
    pub items: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

#[derive(Serialize)]
struct FileOut<'a> {
    version: u32,
    records: &'a [Record],
}

#[derive(Deserialize)]
struct FileIn {
    version: u32,
    records: Vec<Record>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The credential store can't be used, so history can't be kept safely.
    /// `reason` is a plain sentence for the UI; `detail` is the system's own
    /// error text, shown small for anyone troubleshooting.
    NoKeychain { reason: String, detail: String },
    /// A history file exists but this key can't open it (key gone, or the file
    /// is damaged or from a newer Lyra).
    Unreadable,
}

pub struct Store {
    path: PathBuf,
    identity: x25519::Identity,
    /// False for throwaway stores (tests, the debug tour), which must never
    /// touch the real keychain entry.
    keychain: bool,
    /// Newest first.
    pub records: Vec<Record>,
}

impl Store {
    pub fn default_path() -> Option<PathBuf> {
        // Local rather than roaming app data: the history shouldn't follow a
        // Windows profile to other machines.
        dirs::data_local_dir().map(|d| d.join("lyra").join("history.age"))
    }

    /// Opens the history with the key from the credential store. The first
    /// time, both the key and an empty history are created.
    pub fn open() -> Result<Self, OpenError> {
        let path = Self::default_path().ok_or_else(|| OpenError::NoKeychain {
            reason: "This system doesn't give Lyra a folder to keep its history in.".into(),
            detail: String::new(),
        })?;
        let entry = keychain_entry()?;
        let identity = match entry.get_password() {
            Ok(secret) => {
                let secret = Zeroizing::new(secret);
                x25519::Identity::from_str(&secret).map_err(|_| OpenError::Unreadable)?
            }
            Err(keyring::Error::NoEntry) => {
                // A history without its key can never be read again; don't
                // silently replace it, let the user decide.
                if path.exists() {
                    return Err(OpenError::Unreadable);
                }
                let identity = x25519::Identity::generate();
                entry.set_password(identity.to_string().expose_secret()).map_err(keychain_error)?;
                identity
            }
            Err(e) => return Err(keychain_error(e)),
        };
        let mut store = Self::open_with(path, identity)?;
        store.keychain = true;
        Ok(store)
    }

    /// Opens (or starts) a history at `path` with a key the caller holds.
    pub fn open_with(path: PathBuf, identity: x25519::Identity) -> Result<Self, OpenError> {
        let records = match fs::read(&path) {
            Ok(cipher) => {
                let plain = Zeroizing::new(age::decrypt(&identity, &cipher).map_err(|_| OpenError::Unreadable)?);
                let file: FileIn = serde_json::from_slice(&plain).map_err(|_| OpenError::Unreadable)?;
                if file.version > FORMAT_VERSION {
                    return Err(OpenError::Unreadable);
                }
                file.records
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(OpenError::Unreadable),
        };
        Ok(Self { path, identity, keychain: false, records })
    }

    /// Encrypts and writes the whole list. The new file is written next to the
    /// old one and swapped in, so a crash never leaves a half-written history.
    pub fn save(&self) -> io::Result<()> {
        let dir = self.path.parent().ok_or_else(|| io::Error::other("history path has no folder"))?;
        fs::create_dir_all(dir)?;
        restrict(dir, 0o700);

        let plain = Zeroizing::new(
            serde_json::to_vec(&FileOut { version: FORMAT_VERSION, records: &self.records }).map_err(io::Error::other)?,
        );
        let cipher = age::encrypt(&self.identity.to_public(), &plain).map_err(io::Error::other)?;

        // tempfile creates the file readable by the owner only.
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&cipher)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }

    /// Deletes the history file and, for the real store, its key.
    pub fn erase(self) -> Result<(), String> {
        remove_file(&self.path)?;
        if self.keychain { delete_key() } else { Ok(()) }
    }

    pub fn next_id(&self) -> u64 {
        self.records.iter().map(|r| r.id).max().map_or(1, |m| m + 1)
    }

    /// Adds a package at the top. A new package at the same path replaces the
    /// old entry, since the old file is gone.
    pub fn add(&mut self, record: Record) {
        self.records.retain(|r| r.package != record.package);
        self.records.insert(0, record);
        self.records.truncate(MAX_RECORDS);
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.id != id);
        self.records.len() != before
    }

    /// Drops entries older than `keep_days`. `None` keeps everything.
    pub fn prune(&mut self, keep_days: Option<i64>, now: i64) -> bool {
        let Some(days) = keep_days else { return false };
        let cutoff = now - days * 24 * 60 * 60;
        let before = self.records.len();
        self.records.retain(|r| r.created >= cutoff);
        self.records.len() != before
    }

    /// Removes every saved file name, keeping the rest of each entry.
    pub fn forget_names(&mut self) -> bool {
        let mut changed = false;
        for r in &mut self.records {
            if !r.items.is_empty() {
                r.items.clear();
                changed = true;
            }
        }
        changed
    }
}

/// Deletes the history and its key without opening it, e.g. when it can't be
/// read anymore.
pub fn erase_default() -> Result<(), String> {
    if let Some(path) = Store::default_path() {
        remove_file(&path)?;
    }
    delete_key()
}

fn keychain_entry() -> Result<keyring::Entry, OpenError> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(keychain_error)
}

/// What the credential store is called where the user would look for it.
#[cfg(target_os = "macos")]
pub const KEY_STORE: &str = "the macOS Keychain";
#[cfg(target_os = "windows")]
pub const KEY_STORE: &str = "Windows Credential Manager";
#[cfg(all(unix, not(target_os = "macos")))]
pub const KEY_STORE: &str = "the system keyring";

fn keychain_error(e: keyring::Error) -> OpenError {
    let reason = match &e {
        keyring::Error::NoStorageAccess(_) => {
            format!("Lyra wasn't given access to {KEY_STORE}, where the key that locks your history is kept.")
        }
        keyring::Error::PlatformFailure(_) => {
            format!("Lyra couldn't open {KEY_STORE}, where the key that locks your history is kept.")
        }
        _ => format!("Lyra couldn't use {KEY_STORE}, where the key that locks your history is kept."),
    };
    OpenError::NoKeychain { reason, detail: e.to_string() }
}

fn delete_key() -> Result<(), String> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|e| e.to_string())?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("The history key couldn't be removed from the keychain ({e}).")),
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("The history file couldn't be deleted ({e}).")),
    }
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn restrict(_: &Path, _: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u64, name: &str, created: i64) -> Record {
        Record {
            id,
            package: PathBuf::from(format!("/tmp/{name}.lyra")),
            created,
            size: 10,
            item_count: 1,
            files: 1,
            bytes: 5,
            items: vec![Item { name: format!("{name}-secret-plan.pdf"), is_dir: false, size: Some(5) }],
        }
    }

    #[test]
    fn round_trips_and_stays_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.age");
        let key = x25519::Identity::generate();

        let mut store = Store::open_with(path.clone(), key.clone()).unwrap();
        assert!(store.records.is_empty());
        store.add(record(1, "taxes", 100));
        store.save().unwrap();

        let raw = fs::read(&path).unwrap();
        let needle = b"taxes-secret-plan";
        assert!(!raw.windows(needle.len()).any(|w| w == needle), "history must not be plaintext");

        let reopened = Store::open_with(path.clone(), key).unwrap();
        assert_eq!(reopened.records, store.records);

        let wrong = Store::open_with(path, x25519::Identity::generate());
        assert_eq!(wrong.err(), Some(OpenError::Unreadable));
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lyra").join("history.age");
        Store::open_with(path.clone(), x25519::Identity::generate()).unwrap().save().unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn prunes_dedupes_and_forgets_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open_with(dir.path().join("h.age"), x25519::Identity::generate()).unwrap();
        store.add(record(1, "old", 0));
        store.add(record(2, "new", 100 * 86_400));
        store.add(record(3, "new", 100 * 86_400));
        assert_eq!(store.records.len(), 2, "same package path replaces the old entry");
        assert_eq!(store.next_id(), 4);

        assert!(store.prune(Some(30), 100 * 86_400));
        assert_eq!(store.records.iter().map(|r| r.id).collect::<Vec<_>>(), [3]);
        assert!(!store.prune(None, i64::MAX));

        assert!(store.forget_names());
        assert!(store.records[0].items.is_empty());
        assert_eq!(store.records[0].item_count, 1);
        assert!(store.remove(3));
        assert!(!store.remove(3));
    }

    #[test]
    fn erasing_a_throwaway_store_only_deletes_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h.age");
        let store = Store::open_with(path.clone(), x25519::Identity::generate()).unwrap();
        store.save().unwrap();
        store.erase().unwrap();
        assert!(!path.exists());
    }
}
