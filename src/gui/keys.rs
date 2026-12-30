//! The user's keys and contacts.
//!
//! Secret keys live in the operating system's credential store (one entry per
//! key), never on disk. Everything else, names, public keys, creation dates
//! and contacts, is in `keys.json` next to the history. None of that is
//! secret, but the file is still kept readable by the owner only, since the
//! contact list says who you share with.
//!
//! Reading the index never touches the credential store, so opening Lyra
//! doesn't prompt for anything. Secrets are only read when a key is used.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lyra::{ExposeSecret, PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::history::{key_store, keychain_cause};
use super::i18n::tr;

const KEYCHAIN_SERVICE: &str = "Lyra";
const KEYCHAIN_PREFIX: &str = "user-key-";
const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KeyInfo {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub created: i64,
    /// `age1pq1…`
    pub public: String,
    /// Exported to a key file or shown as a recovery key at least once.
    #[serde(default)]
    pub backed_up: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub added: i64,
    pub public: String,
}

#[derive(Serialize, Deserialize, Default)]
struct IndexFile {
    version: u32,
    #[serde(default)]
    default: Option<String>,
    #[serde(default)]
    keys: Vec<KeyInfo>,
    #[serde(default)]
    contacts: Vec<Contact>,
}

/// Where secret keys are kept.
#[derive(Clone)]
pub enum Secrets {
    /// The system credential store.
    System,
    /// In memory only, for tests and the debug tour.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    Memory(Arc<Mutex<HashMap<String, Zeroizing<String>>>>),
}

impl Secrets {
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub fn memory() -> Self {
        Secrets::Memory(Arc::default())
    }

    pub fn put(&self, id: &str, key: &SecretKey) -> Result<(), String> {
        let text = key.to_recovery();
        match self {
            Secrets::System => entry(id)?.set_password(text.expose_secret()).map_err(keychain_error),
            Secrets::Memory(m) => {
                m.lock().expect("not poisoned").insert(id.into(), Zeroizing::new(text.expose_secret().into()));
                Ok(())
            }
        }
    }

    /// The key stored under `id`, or `None` if it's gone.
    pub fn get(&self, id: &str) -> Result<Option<SecretKey>, String> {
        let text = match self {
            Secrets::System => match entry(id)?.get_password() {
                Ok(s) => Zeroizing::new(s),
                Err(keyring::Error::NoEntry) => return Ok(None),
                Err(e) => return Err(keychain_error(e)),
            },
            Secrets::Memory(m) => match m.lock().expect("not poisoned").get(id) {
                Some(s) => s.clone(),
                None => return Ok(None),
            },
        };
        SecretKey::from_recovery(&text)
            .map(Some)
            .map_err(|_| tr!("A key in this computer's keychain is damaged and cannot be used."))
    }

    /// Every key in `ids` that's still there.
    pub fn get_all(&self, ids: &[String]) -> Result<Vec<SecretKey>, String> {
        let mut keys = Vec::new();
        for id in ids {
            if let Some(k) = self.get(id)? {
                keys.push(k);
            }
        }
        Ok(keys)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        match self {
            Secrets::System => match entry(id)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(keychain_error(e)),
            },
            Secrets::Memory(m) => {
                m.lock().expect("not poisoned").remove(id);
                Ok(())
            }
        }
    }
}

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYCHAIN_SERVICE, &format!("{KEYCHAIN_PREFIX}{id}")).map_err(keychain_error)
}

fn keychain_error(e: keyring::Error) -> String {
    let e = keychain_cause(&e);
    match e {
        keyring::Error::NoStorageAccess(_) => {
            tr!("Lyra was not given access to {0}, which stores your keys ({1}).", key_store(), e)
        }
        _ => tr!("Lyra could not use {0}, which stores your keys ({1}).", key_store(), e),
    }
}

/// A key that's already in the list, by name.
#[derive(Debug, PartialEq, Eq)]
pub enum Existing {
    Key(String),
    Contact(String),
}

pub struct Keyring {
    path: PathBuf,
    pub secrets: Secrets,
    pub default: Option<String>,
    pub keys: Vec<KeyInfo>,
    pub contacts: Vec<Contact>,
}

impl Keyring {
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("lyra").join("keys.json"))
    }

    /// Reads the index at `path`. A missing file is an empty keyring; a
    /// damaged one is an error, so it's never silently replaced.
    pub fn open(path: PathBuf, secrets: Secrets) -> Result<Self, String> {
        let file = match fs::read(&path) {
            Ok(bytes) => {
                let file: IndexFile = serde_json::from_slice(&bytes)
                    .map_err(|e| tr!("{0} is damaged ({1}).", path.display(), e))?;
                if file.version > FORMAT_VERSION {
                    return Err(tr!("{} was created by a newer version of Lyra.", path.display()));
                }
                file
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => IndexFile::default(),
            Err(e) => return Err(tr!("{0} could not be read ({1}).", path.display(), e)),
        };
        let mut ring = Self { path, secrets, default: file.default, keys: file.keys, contacts: file.contacts };
        ring.fix_default();
        Ok(ring)
    }

    pub fn save(&self) -> io::Result<()> {
        let dir = self.path.parent().ok_or_else(|| io::Error::other("keys path has no folder"))?;
        fs::create_dir_all(dir)?;
        let file = IndexFile {
            version: FORMAT_VERSION,
            default: self.default.clone(),
            keys: self.keys.clone(),
            contacts: self.contacts.clone(),
        };
        let json = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        // tempfile creates the file readable by the owner only
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&json)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }

    /// The default key, or the first one if the default is gone.
    fn fix_default(&mut self) {
        if !self.keys.iter().any(|k| Some(&k.id) == self.default.as_ref()) {
            self.default = self.keys.first().map(|k| k.id.clone());
        }
    }

    pub fn key(&self, id: &str) -> Option<&KeyInfo> {
        self.keys.iter().find(|k| k.id == id)
    }

    pub fn contact(&self, id: &str) -> Option<&Contact> {
        self.contacts.iter().find(|c| c.id == id)
    }

    pub fn default_key(&self) -> Option<&KeyInfo> {
        self.default.as_deref().and_then(|id| self.key(id))
    }

    pub fn key_ids(&self) -> Vec<String> {
        self.keys.iter().map(|k| k.id.clone()).collect()
    }

    /// What `public` is already saved as, if anything.
    pub fn existing(&self, public: &PublicKey) -> Option<Existing> {
        let text = public.to_string();
        if let Some(k) = self.keys.iter().find(|k| k.public == text) {
            return Some(Existing::Key(k.name.clone()));
        }
        self.contacts.iter().find(|c| c.public == text).map(|c| Existing::Contact(c.name.clone()))
    }

    pub fn add_key(&mut self, id: String, name: String, created: i64, public: &PublicKey, backed_up: bool) {
        self.keys.push(KeyInfo { id, name, created, public: public.to_string(), backed_up });
        self.fix_default();
    }

    pub fn remove_key(&mut self, id: &str) -> Option<KeyInfo> {
        let i = self.keys.iter().position(|k| k.id == id)?;
        let removed = self.keys.remove(i);
        self.fix_default();
        Some(removed)
    }

    pub fn add_contact(&mut self, name: String, added: i64, public: &PublicKey) -> String {
        let id = new_id();
        self.contacts.push(Contact { id: id.clone(), name, added, public: public.to_string() });
        id
    }

    pub fn remove_contact(&mut self, id: &str) -> bool {
        let before = self.contacts.len();
        self.contacts.retain(|c| c.id != id);
        self.contacts.len() != before
    }
}

/// A random id for a key or contact. Not derived from the key, so the
/// credential store's entry names say nothing about it.
pub fn new_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("the system random number generator failed");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Turns a typed or imported name into one that's safe to show and store:
/// trimmed, no control characters or text-direction overrides, not too long.
pub fn clean_name(name: &str) -> String {
    name.chars().filter(|&c| lyra::is_safe_name_char(c)).collect::<String>().trim().chars().take(60).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_round_trips_and_keeps_secrets_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lyra").join("keys.json");
        let secrets = Secrets::memory();
        let mut ring = Keyring::open(path.clone(), secrets.clone()).unwrap();
        assert!(ring.keys.is_empty());

        let key = SecretKey::generate();
        let id = new_id();
        secrets.put(&id, &key).unwrap();
        ring.add_key(id.clone(), "Laptop".into(), 1, &key.public_key(), false);
        assert_eq!(ring.default.as_deref(), Some(id.as_str()), "the first key becomes the default");
        let friend = SecretKey::generate().public_key();
        ring.add_contact("Ada".into(), 2, &friend);
        ring.save().unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(key.to_recovery().expose_secret()), "secret keys never go in the index");

        let reopened = Keyring::open(path.clone(), secrets.clone()).unwrap();
        assert_eq!(reopened.keys, ring.keys);
        assert_eq!(reopened.contacts, ring.contacts);
        assert_eq!(reopened.existing(&friend), Some(Existing::Contact("Ada".into())));
        assert_eq!(reopened.existing(&key.public_key()), Some(Existing::Key("Laptop".into())));
        assert_eq!(secrets.get_all(&reopened.key_ids()).unwrap()[0].public_key(), key.public_key());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn removing_the_default_picks_another() {
        let dir = tempfile::tempdir().unwrap();
        let mut ring = Keyring::open(dir.path().join("k.json"), Secrets::memory()).unwrap();
        let (a, b) = (new_id(), new_id());
        ring.add_key(a.clone(), "A".into(), 1, &SecretKey::generate().public_key(), false);
        ring.add_key(b.clone(), "B".into(), 2, &SecretKey::generate().public_key(), false);
        assert_eq!(ring.default.as_deref(), Some(a.as_str()));
        ring.remove_key(&a);
        assert_eq!(ring.default.as_deref(), Some(b.as_str()));
        ring.remove_key(&b);
        assert_eq!(ring.default, None);
    }

    #[test]
    fn damaged_index_is_an_error_not_a_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        fs::write(&path, b"{ not json").unwrap();
        assert!(Keyring::open(path.clone(), Secrets::memory()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Work\nlaptop  "), "Worklaptop");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 60);
        assert_eq!(clean_name("Ada\u{202e}gpj.exe"), "Adagpj.exe");
        assert_eq!(clean_name("\u{2067}Bob\u{2069}"), "Bob");
    }
}
