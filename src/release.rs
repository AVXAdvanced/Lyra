//! Signed update manifests.
//!
//! Every release that Lyra may offer carries two small files next to its
//! downloads:
//!
//! - [`MANIFEST_NAME`]: JSON listing the version, how important the update is
//!   ([`Importance`]) and, for each platform, the file to download with its
//!   size and SHA-256.
//! - [`SIGNATURE_NAME`]: an Ed25519 signature over the manifest's exact bytes,
//!   made with one of the release keys.
//!
//! Lyra has the *public* halves of the release keys built in
//! ([`PUBLIC_KEYS`]) and trusts a manifest only if one of them verifies its
//! signature. Everything else the GitHub release says (its notes, which files
//! it has) is only displayed or used to find the manifest; what gets installed
//! is decided by the signed manifest alone. Without a valid signature a
//! release is treated as if it didn't exist.
//!
//! The private halves never leave the maintainer's computer. They are made and
//! used by `examples/release.rs`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The manifest's file name in a GitHub release.
pub const MANIFEST_NAME: &str = "lyra-update.json";
/// The signature's file name in a GitHub release.
pub const SIGNATURE_NAME: &str = "lyra-update.json.sig";

/// Release keys whose signatures Lyra accepts: the main key first, then the
/// backup. Either one is enough. To replace a key (lost or leaked), publish a
/// release signed with the other one that has the new key here instead.
///
/// Public keys are not secret: they can only check signatures.
pub const PUBLIC_KEYS: &[[u8; 32]] = &[
    // main: 9e69c609cf428ead8342cef72199f6eab721aa644f22a52ceb93802f3abadc90
    [0x9e, 0x69, 0xc6, 0x09, 0xcf, 0x42, 0x8e, 0xad, 0x83, 0x42, 0xce, 0xf7, 0x21, 0x99, 0xf6, 0xea, 0xb7, 0x21, 0xaa, 0x64, 0x4f, 0x22, 0xa5, 0x2c, 0xeb, 0x93, 0x80, 0x2f, 0x3a, 0xba, 0xdc, 0x90],
    // backup: 89e7caa5d0b8abd9e5aa4d276a0eb6803d53f50fb4cac1a528c11c4a36dcf346
    [0x89, 0xe7, 0xca, 0xa5, 0xd0, 0xb8, 0xab, 0xd9, 0xe5, 0xaa, 0x4d, 0x27, 0x6a, 0x0e, 0xb6, 0x80, 0x3d, 0x53, 0xf5, 0x0f, 0xb4, 0xca, 0xc1, 0xa5, 0x28, 0xc1, 0x1c, 0x4a, 0x36, 0xdc, 0xf3, 0x46],
];

/// The manifest format written and understood by this version.
pub const FORMAT: u32 = 1;

/// Signed before the manifest's bytes, so a signature made with a release
/// key for anything else can never pass as a manifest signature.
const CONTEXT: &[u8] = b"lyra update manifest v1\0";

/// Manifests are tiny; anything bigger is refused before it's parsed.
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// How an update is offered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Importance {
    /// Offered as usual, installed from inside Lyra.
    #[default]
    Normal,
    /// Installed from inside Lyra, with a banner next to the wordmark and a
    /// reminder each time Lyra starts.
    Important,
    /// Shown, but must be downloaded and installed by hand: Lyra only opens
    /// the release page and won't install it itself.
    Manual,
    /// Never offered.
    Hidden,
}

impl Importance {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "normal" => Some(Self::Normal),
            "important" => Some(Self::Important),
            "manual" => Some(Self::Manual),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }

    /// Whether Lyra may download and install it by itself.
    pub fn installable(self) -> bool {
        matches!(self, Self::Normal | Self::Important)
    }
}

/// One downloadable file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    /// Which build this is; see [`platform`].
    pub platform: String,
    /// The file's name in the GitHub release.
    pub name: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha256: String,
    /// Built with `unstable = true` in flags.toml. Only decides the colour the
    /// update is shown in. It's here, and left out when false, because up to
    /// 0.10.0 Lyra refuses a [`Manifest`] with a field it doesn't know, but
    /// not a file with one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unstable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    /// Always `lyra`.
    pub app: String,
    /// Without a leading `v`; must match the release's tag.
    pub version: String,
    pub importance: Importance,
    pub files: Vec<Asset>,
}

impl Manifest {
    /// The download for the platform this Lyra was built for, if the release
    /// has one.
    pub fn asset_for_this_platform(&self) -> Option<&Asset> {
        let platform = platform()?;
        self.files.iter().find(|f| f.platform == platform)
    }

    /// Whether the release is for this platform. One that doesn't list any
    /// files (only a manual one can) doesn't say, so it may be.
    pub fn is_for_this_platform(&self) -> bool {
        self.files.is_empty() || self.asset_for_this_platform().is_some()
    }

    /// Whether it's an unstable build. All its files are, or none.
    pub fn is_unstable(&self) -> bool {
        self.files.iter().any(|f| f.unstable)
    }
}

/// The platforms releases are made for, by their name in a manifest, with
/// the file Lyra updates itself from. It's also what `examples/release.rs`
/// signs: a file under any other name isn't part of a release.
pub fn downloads(version: &str) -> [(&'static str, String); 3] {
    [
        // one universal app for Intel and Apple Silicon
        ("macos", format!("Lyra-{version}-macos.tar.gz")),
        // The program itself, which is all there is to install. Without the
        // version: an update keeps the name the file already has.
        ("windows-x64", "Lyra.exe".to_string()),
        ("linux-x64", format!("Lyra-{version}-linux-x64.tar.gz")),
    ]
}

/// The name of this build's platform in a manifest, if releases are made
/// for it.
pub fn platform() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("macos")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("windows-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x64")
    } else {
        None
    }
}

/// The signature file: which key made the signature, and the signature.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureFile {
    /// Hex of the public key.
    key: String,
    /// Hex of the 64-byte Ed25519 signature.
    signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// No key built into this Lyra made the signature.
    UnknownKey,
    BadSignature,
    /// The signature is no use for this release: it can't be read, or it was
    /// made for something else, such as another version.
    Mismatch(&'static str),
    /// Signed for this release, but broken.
    Invalid(&'static str),
    /// Signed for this release, in a format from after this Lyra. It's
    /// genuine, but has to be installed by hand. `hidden` if it says it
    /// shouldn't be offered.
    Newer { hidden: bool },
}

impl std::error::Error for VerifyError {}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownKey => f.write_str("signed with a key that is unknown to this version"),
            Self::BadSignature => f.write_str("the signature does not match"),
            Self::Mismatch(why) | Self::Invalid(why) => f.write_str(why),
            Self::Newer { .. } => f.write_str("made for a newer version of Lyra"),
        }
    }
}

/// Checks `signature` (the signature file's contents) against `manifest` (the
/// manifest file's exact bytes) with the given trusted keys, then parses the
/// manifest. `version` is the release's version, from its tag: the manifest
/// must be for that release.
pub fn verify(manifest: &[u8], signature: &[u8], keys: &[[u8; 32]], version: &str) -> Result<Manifest, VerifyError> {
    let sig: SignatureFile = serde_json::from_slice(signature).map_err(|_| VerifyError::Mismatch("unreadable signature file"))?;
    let key: [u8; 32] = from_hex(&sig.key).ok_or(VerifyError::Mismatch("unreadable signature file"))?;
    let bytes: [u8; 64] = from_hex(&sig.signature).ok_or(VerifyError::Mismatch("unreadable signature file"))?;
    if !keys.contains(&key) {
        return Err(VerifyError::UnknownKey);
    }
    let public = ed25519_dalek::VerifyingKey::from_bytes(&key).map_err(|_| VerifyError::UnknownKey)?;
    let signature = ed25519_dalek::Signature::from_bytes(&bytes);
    public.verify_strict(&signed_message(manifest), &signature).map_err(|_| VerifyError::BadSignature)?;

    // Only now is it worth reading.
    let value: serde_json::Value =
        serde_json::from_slice(manifest).map_err(|_| VerifyError::Invalid("unreadable manifest"))?;
    // First what every format has to say, so a genuine manifest for one
    // release can't pass for another, whatever its format.
    if value["app"] != "lyra" {
        return Err(VerifyError::Mismatch("manifest is for another app"));
    }
    if value["version"] != version {
        return Err(VerifyError::Mismatch("manifest is for another version"));
    }
    if value["format"].as_u64().is_some_and(|f| f > FORMAT.into()) {
        return Err(VerifyError::Newer { hidden: value["importance"] == "hidden" });
    }
    let parsed: Manifest = serde_json::from_value(value).map_err(|_| VerifyError::Invalid("unreadable manifest"))?;
    if parsed.format != FORMAT {
        return Err(VerifyError::Invalid("manifest format not supported"));
    }
    for file in &parsed.files {
        if !is_safe_asset_name(&file.name) {
            return Err(VerifyError::Invalid("unsafe file name in manifest"));
        }
        if from_hex::<32>(&file.sha256).is_none() {
            return Err(VerifyError::Invalid("bad checksum in manifest"));
        }
    }
    Ok(parsed)
}

/// Signs a manifest's bytes with a release key's 32-byte secret, giving the
/// contents of the signature file. Used by `examples/release.rs`.
pub fn sign(manifest: &[u8], secret: &[u8; 32]) -> String {
    use ed25519_dalek::Signer;
    let key = ed25519_dalek::SigningKey::from_bytes(secret);
    let signature = key.sign(&signed_message(manifest));
    let file = SignatureFile { key: to_hex(key.verifying_key().as_bytes()), signature: to_hex(&signature.to_bytes()) };
    serde_json::to_string_pretty(&file).expect("plain strings serialize") + "\n"
}

/// The public key belonging to a release key's secret.
pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(secret).verifying_key().to_bytes()
}

fn signed_message(manifest: &[u8]) -> Vec<u8> {
    [CONTEXT, manifest].concat()
}

/// What release file names are made of: no paths, nothing a URL or shell
/// would treat specially.
pub fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-._+".contains(c))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != N * 2 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: [u8; 32] = [7; 32];
    const OTHER: [u8; 32] = [9; 32];

    fn manifest(version: &str) -> Vec<u8> {
        let m = Manifest {
            format: FORMAT,
            app: "lyra".into(),
            version: version.into(),
            importance: Importance::Important,
            files: vec![Asset {
                platform: "macos".into(),
                name: format!("Lyra-{version}-macos.tar.gz"),
                size: 3,
                sha256: sha256_hex(b"abc"),
                unstable: false,
            }],
        };
        serde_json::to_vec_pretty(&m).unwrap()
    }

    #[test]
    fn accepts_a_signed_manifest() {
        let m = manifest("0.5.0");
        let sig = sign(&m, &SECRET);
        let parsed = verify(&m, sig.as_bytes(), &[public_key(&OTHER), public_key(&SECRET)], "0.5.0").unwrap();
        assert_eq!(parsed.importance, Importance::Important);
        assert_eq!(parsed.files[0].sha256, sha256_hex(b"abc"));
    }

    /// Lyra up to 0.10.0 reads manifests like this; what it can't read, it
    /// doesn't offer.
    #[test]
    fn unstable_releases_are_marked_so_older_versions_can_read_them() {
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct OldAsset {
            platform: String,
            name: String,
            size: u64,
            sha256: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct OldManifest {
            format: u32,
            app: String,
            version: String,
            importance: Importance,
            files: Vec<OldAsset>,
        }

        let stable = manifest("0.12.0");
        // the same as ever
        assert!(!String::from_utf8(stable.clone()).unwrap().contains("unstable"));
        let mut marked: Manifest = serde_json::from_slice(&stable).unwrap();
        assert!(!marked.is_unstable());
        marked.files[0].unstable = true;
        let unstable = serde_json::to_vec_pretty(&marked).unwrap();

        for (bytes, expected) in [(stable, false), (unstable, true)] {
            assert!(serde_json::from_slice::<OldManifest>(&bytes).is_ok());
            let sig = sign(&bytes, &SECRET);
            let parsed = verify(&bytes, sig.as_bytes(), &[public_key(&SECRET)], "0.12.0").unwrap();
            assert_eq!(parsed.is_unstable(), expected);
        }
    }

    #[test]
    fn refuses_unknown_keys_and_tampering() {
        let m = manifest("0.5.0");
        let sig = sign(&m, &SECRET);
        assert_eq!(verify(&m, sig.as_bytes(), &[public_key(&OTHER)], "0.5.0"), Err(VerifyError::UnknownKey));
        assert_eq!(verify(&m, sig.as_bytes(), &[], "0.5.0"), Err(VerifyError::UnknownKey));

        let tampered = String::from_utf8(m.clone()).unwrap().replace("important", "normal");
        let keys = [public_key(&SECRET)];
        assert_eq!(verify(tampered.as_bytes(), sig.as_bytes(), &keys, "0.5.0"), Err(VerifyError::BadSignature));

        // a valid signature claiming to be from a trusted key it wasn't made with
        let forged = sign(&m, &OTHER).replace(&to_hex(&public_key(&OTHER)), &to_hex(&public_key(&SECRET)));
        assert_eq!(verify(&m, forged.as_bytes(), &keys, "0.5.0"), Err(VerifyError::BadSignature));
    }

    #[test]
    fn manifest_must_match_the_release() {
        let m = manifest("0.5.0");
        let sig = sign(&m, &SECRET);
        assert!(matches!(verify(&m, sig.as_bytes(), &[public_key(&SECRET)], "0.9.0"), Err(VerifyError::Mismatch(_))));
    }

    #[test]
    fn newer_formats_count_only_when_signed() {
        let keys = [public_key(&SECRET)];
        let newer = |importance: &str, version: &str| {
            format!(r#"{{"format": 2, "app": "lyra", "version": "{version}", "importance": "{importance}", "new": []}}"#)
        };
        let check = |m: &str, secret| verify(m.as_bytes(), sign(m.as_bytes(), secret).as_bytes(), &keys, "0.9.0");
        assert_eq!(check(&newer("normal", "0.9.0"), &SECRET), Err(VerifyError::Newer { hidden: false }));
        assert_eq!(check(&newer("hidden", "0.9.0"), &SECRET), Err(VerifyError::Newer { hidden: true }));
        // not a way around the signature, or to pass off another version
        assert_eq!(check(&newer("normal", "0.9.0"), &OTHER), Err(VerifyError::UnknownKey));
        assert!(matches!(check(&newer("normal", "0.8.0"), &SECRET), Err(VerifyError::Mismatch(_))));
        let m = newer("normal", "0.9.0");
        assert!(matches!(verify(m.as_bytes(), b"{}", &keys, "0.9.0"), Err(VerifyError::Mismatch(_))));
    }

    #[test]
    fn refuses_unsafe_names() {
        let m = String::from_utf8(manifest("0.5.0")).unwrap().replace("Lyra-0.5.0-macos.tar.gz", "../evil");
        let sig = sign(m.as_bytes(), &SECRET);
        assert!(matches!(verify(m.as_bytes(), sig.as_bytes(), &[public_key(&SECRET)], "0.5.0"), Err(VerifyError::Invalid(_))));
        for bad in ["", ".hidden", "a/b", "a b", "a?b", "a%2fb"] {
            assert!(!is_safe_asset_name(bad), "{bad}");
        }
        assert!(is_safe_asset_name("Lyra-0.5.0-macos.tar.gz"));
    }

    #[test]
    fn knows_which_releases_are_for_this_platform() {
        let mut m: Manifest = serde_json::from_slice(&manifest("0.5.0")).unwrap();
        m.files[0].platform = "amiga".into();
        assert!(!m.is_for_this_platform());
        m.files.clear();
        assert!(m.is_for_this_platform());
        let names = downloads("0.5.0");
        assert!(names.iter().all(|(_, name)| is_safe_asset_name(name)));
        if let Some(platform) = platform() {
            assert!(names.iter().any(|(p, _)| *p == platform));
        }
    }

    /// Two different, valid Ed25519 public keys: main, then backup.
    #[test]
    fn release_keys_are_usable() {
        assert_eq!(PUBLIC_KEYS.len(), 2);
        assert_ne!(PUBLIC_KEYS[0], PUBLIC_KEYS[1]);
        for key in PUBLIC_KEYS {
            assert!(ed25519_dalek::VerifyingKey::from_bytes(key).is_ok());
        }
    }

    #[test]
    fn hex_roundtrip() {
        let bytes = [0u8, 1, 0xab, 0xff];
        assert_eq!(from_hex::<4>(&to_hex(&bytes)), Some(bytes));
        assert_eq!(from_hex::<4>("00"), None);
        assert_eq!(from_hex::<1>("zz"), None);
    }
}
