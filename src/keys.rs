//! Keys: an alternative to passwords.
//!
//! A key is an age hybrid post-quantum key pair (ML-KEM-768 + X25519). The
//! public half can be handed to anyone; packages locked to it can only be
//! opened with the secret half. A package can be locked to several public
//! keys at once, so it can be shared without sharing a password.
//!
//! Moving a secret key to another device happens through a key file: the key,
//! its name and creation time, encrypted with age's scrypt passphrase mode.
//!
//! ```text
//! +--------+---------+----------------------------------------------+
//! | "LYRK" | version | age (scrypt passphrase) encrypted stream     |
//! | 4 B    | 1 B     |   └─ plaintext: JSON {name, created, key}    |
//! +--------+---------+----------------------------------------------+
//! ```
//!
//! The passphrase is normally one Lyra generates (120 random bits, shown on
//! screen, never stored), so the file is safe to carry over untrusted routes.

use std::fmt;
use std::io::{Read, Write};
use std::iter;
use std::str::FromStr;

use age::pq;
use age::secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::error::{LyraError, Result, classify_read_error};

/// File extension for exported secret keys (without the dot).
pub const KEY_FILE_EXTENSION: &str = "lyrakey";
/// File extension for shared public keys (without the dot).
pub const PUBLIC_KEY_EXTENSION: &str = "lyrapub";

const KEY_MAGIC: &[u8; 4] = b"LYRK";
const KEY_VERSION: u8 = 1;

/// Crockford base32: no I, L, O or U, so nothing reads as something else.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const PASSPHRASE_GROUPS: usize = 6;
const PASSPHRASE_GROUP_LEN: usize = 4;

/// The secret half of a key. Never printed by `Debug`.
#[derive(Clone)]
pub struct SecretKey(pq::Identity);

impl SecretKey {
    pub fn generate() -> Self {
        Self(pq::Identity::generate())
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey(self.0.to_public())
    }

    /// The key as text (`AGE-SECRET-KEY-PQ-1…`), for writing down. Anyone who
    /// sees it can open every package locked to this key.
    pub fn to_recovery(&self) -> SecretString {
        self.0.to_string()
    }

    /// Reads a key from its recovery text. Spaces, line breaks and case are
    /// ignored, so it can be typed back in however it was written down.
    pub fn from_recovery(text: &str) -> Result<Self> {
        let cleaned: Zeroizing<String> =
            Zeroizing::new(text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase());
        pq::Identity::from_str(&cleaned).map(Self).map_err(|_| LyraError::InvalidKey)
    }

    pub(crate) fn identity(&self) -> &pq::Identity {
        &self.0
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretKey({})", self.public_key().fingerprint())
    }
}

/// The public half of a key: safe to share, can only lock.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicKey(pq::Recipient);

impl PublicKey {
    /// A short, stable label for comparing keys by eye, e.g. `K3F9 2QXA 7MLD 0PRT`.
    /// It's 80 bits of SHA-256 over the key's text form: plenty to notice a
    /// swapped key, not meant as a cryptographic identifier.
    pub fn fingerprint(&self) -> String {
        let digest = Sha256::digest(self.to_string().as_bytes());
        let chars = base32(&digest[..10]);
        chars
            .as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).expect("ascii"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn recipient(&self) -> &pq::Recipient {
        &self.0
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.fingerprint())
    }
}

impl FromStr for PublicKey {
    type Err = LyraError;

    /// Parses `age1pq1…`, ignoring whitespace and line breaks.
    fn from_str(s: &str) -> Result<Self> {
        let cleaned: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
        pq::Recipient::from_str(&cleaned).map(Self).map_err(|_| LyraError::InvalidKey)
    }
}

/// Reads a public key from pasted text or a `.lyrapub` file. Lines starting
/// with `#` are comments; a `# name: …` comment suggests a name for it.
pub fn parse_public_key(text: &str) -> Result<(Option<String>, PublicKey)> {
    let mut name = None;
    let mut body = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(comment) = line.strip_prefix('#') {
            if let Some(n) = comment.trim().strip_prefix("name:") {
                let n = n.trim();
                if !n.is_empty() {
                    name = Some(n.to_string());
                }
            }
        } else {
            body.push_str(line);
        }
    }
    if body.is_empty() {
        return Err(LyraError::InvalidKey);
    }
    Ok((name, body.parse()?))
}

/// Whether a character is safe to show in a name: not a control character
/// and not one of the invisible ones that change the direction of the text
/// after them, which could make a name read as something it isn't
/// (e.g. one ending "\u{202e}txt.exe" shows as "…exe.txt").
pub fn is_safe_name_char(c: char) -> bool {
    !c.is_control()
        && !matches!(c,
            '\u{200e}' | '\u{200f}' // left-to-right and right-to-left marks
            | '\u{202a}'..='\u{202e}' // embeddings and overrides
            | '\u{2066}'..='\u{2069}' // isolates
            | '\u{061c}' // Arabic letter mark
        )
}

/// The contents of a `.lyrapub` file.
pub fn public_key_file(name: &str, key: &PublicKey) -> String {
    let name: String = name.chars().filter(|&c| is_safe_name_char(c)).collect();
    format!(
        "# Lyra public key\n\
         # name: {name}\n\
         # fingerprint: {}\n\
         # Packages locked to this key can only be opened by its owner. It can't open anything itself.\n\
         {key}\n",
        key.fingerprint()
    )
}

/// A secret key with the details that travel with it in a key file.
#[derive(Debug, Clone)]
pub struct KeyBundle {
    pub name: String,
    /// Unix seconds.
    pub created: i64,
    pub key: SecretKey,
}

#[derive(Serialize, Deserialize)]
struct KeyFileBody {
    name: String,
    created: i64,
    key: String,
}

/// Encrypts a key into the contents of a `.lyrakey` file.
///
/// `work_factor` is the scrypt cost (log2 N); `None` lets age pick one that
/// takes about a second. Only tests should lower it.
pub fn export_key(bundle: &KeyBundle, passphrase: SecretString, work_factor: Option<u8>) -> Result<Vec<u8>> {
    if passphrase.expose_secret().is_empty() {
        return Err(LyraError::EmptyPassphrase);
    }
    let recovery = bundle.key.to_recovery();
    let body = Zeroizing::new(
        serde_json::to_vec(&KeyFileBody {
            name: bundle.name.clone(),
            created: bundle.created,
            key: recovery.expose_secret().to_string(),
        })
        .map_err(|e| LyraError::Crypto(e.to_string()))?,
    );

    let mut recipient = age::scrypt::Recipient::new(passphrase);
    if let Some(log_n) = work_factor {
        recipient.set_work_factor(log_n);
    }
    let mut out = Vec::new();
    out.extend_from_slice(KEY_MAGIC);
    out.push(KEY_VERSION);
    let encryptor = age::Encryptor::with_recipients(iter::once(&recipient as _))?;
    let mut writer = encryptor.wrap_output(&mut out)?;
    writer.write_all(&body)?;
    writer.finish()?;
    Ok(out)
}

/// Decrypts the contents of a `.lyrakey` file.
///
/// If the passphrase looks like one Lyra generated but was typed with
/// different spacing, case or look-alike letters, it's tidied up and tried
/// again, so `k3f9 2qxa …` opens a file locked with `K3F9-2QXA-…`.
pub fn import_key(bytes: &[u8], passphrase: SecretString) -> Result<KeyBundle> {
    if bytes.len() < 5 || &bytes[..4] != KEY_MAGIC {
        return Err(LyraError::NotAKeyFile);
    }
    if bytes[4] != KEY_VERSION {
        return Err(LyraError::UnsupportedKeyFile(bytes[4]));
    }
    let payload = &bytes[5..];
    let tidy = normalize_passphrase(passphrase.expose_secret())
        .filter(|t| t.expose_secret() != passphrase.expose_secret());
    match open_key_file(payload, passphrase) {
        Err(LyraError::WrongPassphrase) if tidy.is_some() => open_key_file(payload, tidy.expect("checked")),
        other => other,
    }
}

fn open_key_file(payload: &[u8], passphrase: SecretString) -> Result<KeyBundle> {
    let decryptor = age::Decryptor::new_buffered(payload)?;
    if !decryptor.is_scrypt() {
        return Err(LyraError::Corrupted);
    }
    let identity = age::scrypt::Identity::new(passphrase);
    let mut reader = decryptor.decrypt(iter::once(&identity as _))?;
    let mut body = Zeroizing::new(Vec::new());
    reader.read_to_end(&mut body).map_err(classify_read_error)?;
    let file: KeyFileBody = serde_json::from_slice(&body).map_err(|_| LyraError::Corrupted)?;
    let recovery = Zeroizing::new(file.key);
    Ok(KeyBundle { name: file.name, created: file.created, key: SecretKey::from_recovery(&recovery)? })
}

/// A passphrase for a key file: 24 random Crockford base32 characters in
/// groups of four, e.g. `K3F9-2QXA-7MLD-0PRT-WB4E-HN6C`. That's 120 bits, far
/// beyond guessing even before scrypt slows each guess down.
pub fn generate_passphrase() -> SecretString {
    let mut bytes = Zeroizing::new([0u8; PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN]);
    getrandom::fill(bytes.as_mut()).expect("the system random number generator failed");
    let mut out = String::with_capacity(bytes.len() + PASSPHRASE_GROUPS);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && i % PASSPHRASE_GROUP_LEN == 0 {
            out.push('-');
        }
        // 256 is a multiple of 32, so this is uniform
        out.push(ALPHABET[(*b & 31) as usize] as char);
    }
    SecretString::from(out)
}

/// If `text` has the shape of a generated passphrase, its canonical form.
fn normalize_passphrase(text: &str) -> Option<SecretString> {
    let mut chars = Zeroizing::new(String::new());
    for c in text.chars() {
        let c = match c.to_ascii_uppercase() {
            ' ' | '-' | '\t' | '\n' | '\r' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c if c.is_ascii() && ALPHABET.contains(&(c as u8)) => c,
            _ => return None,
        };
        chars.push(c);
    }
    if chars.len() != PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN {
        return None;
    }
    let grouped = chars
        .as_bytes()
        .chunks(PASSPHRASE_GROUP_LEN)
        .map(|c| std::str::from_utf8(c).expect("ascii"))
        .collect::<Vec<_>>()
        .join("-");
    Some(SecretString::from(grouped))
}

fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passphrases_are_well_formed_and_normalize() {
        let p = generate_passphrase();
        let s = p.expose_secret();
        assert_eq!(s.len(), 29);
        assert_eq!(s.split('-').count(), 6);
        assert_ne!(s, generate_passphrase().expose_secret());

        let messy = s.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
        assert_eq!(normalize_passphrase(&messy).unwrap().expose_secret(), s);
        assert!(normalize_passphrase("correct horse battery staple").is_none());
    }

    #[test]
    fn names_lose_direction_overrides() {
        let key = SecretKey::generate().public_key();
        let file = public_key_file("Ada\u{202e}gpj.exe\u{2066}", &key);
        assert!(file.contains("# name: Adagpj.exe\n"));
    }

    #[test]
    fn fingerprint_is_stable_and_short() {
        let key = SecretKey::generate().public_key();
        let fp = key.fingerprint();
        assert_eq!(fp, key.fingerprint());
        assert_eq!(fp.len(), 19);
        assert_ne!(fp, SecretKey::generate().public_key().fingerprint());
    }
}
