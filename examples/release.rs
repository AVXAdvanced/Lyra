//! Release keys and signed update manifests, for the maintainer.
//!
//!     cargo run --example release -- keygen
//!     cargo run --example release -- pack [path/to/Lyra.app]
//!     cargo run --example release -- sign normal|important|manual|hidden [--backup]
//!     cargo run --example release -- check
//!
//! `scripts/release.sh` runs `pack` and `sign` after building; see the
//! "Updates and releases" section of the README.
//!
//! - `keygen` makes the main and backup release keys, each encrypted with its
//!   own passphrase, in `~/.lyra-release/`, and prints their public halves for
//!   `PUBLIC_KEYS` in `src/release.rs`. It never overwrites a key.
//! - `pack` turns the universal app that `scripts/macos-dmg.sh` builds
//!   (`target/release/universal/Lyra.app`, the same one that goes into the
//!   disk image) into the download Lyra installs from,
//!   `target/release-upload/<version>/Lyra-<version>-macos.tar.gz`.
//! - `sign` writes the manifest for everything in that folder and signs it
//!   with the main key (or the backup key, with `--backup`). It asks for the
//!   key's passphrase; the key is only ever decrypted in memory.
//! - `check` downloads the manifest, signature and files from the published
//!   GitHub release and checks them exactly as Lyra would.
//!
//! The private keys must never be committed, uploaded or shared. Only the
//! public halves go into the code.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use lyra::release::{self, Asset, Importance, Manifest};
use lyra::SecretString;
use zeroize::Zeroize;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO_URL: &str = "https://github.com/AVXAdvanced/Lyra";
/// Inside each encrypted key file, before the key, so a wrong file is
/// recognised as such.
const KEY_HEADER: &str = "lyra release key v1\n";

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["keygen"] => keygen(),
        ["pack"] => pack(None),
        ["pack", app] => pack(Some(Path::new(app))),
        ["sign", level] => sign(level, false),
        ["sign", level, "--backup"] => sign(level, true),
        ["check"] => check(),
        _ => {
            eprintln!("usage: cargo run --example release -- keygen | pack [app] | sign <normal|important|manual|hidden> [--backup] | check");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("release: {e}");
        std::process::exit(1);
    }
}

/// `~/.lyra-release`: outside the repository, so the keys can't be committed.
fn key_dir() -> Result<PathBuf> {
    Ok(dirs::home_dir().ok_or("no home folder")?.join(".lyra-release"))
}

fn upload_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("release-upload").join(VERSION)
}

fn mac_asset_name() -> String {
    format!("Lyra-{VERSION}-macos.tar.gz")
}

// ---- keygen ----

fn keygen() -> Result {
    let dir = key_dir()?;
    let main = dir.join("main.key");
    let backup = dir.join("backup.key");
    for path in [&main, &backup] {
        if path.exists() {
            return Err(format!("{} already exists; keygen never replaces a key", path.display()).into());
        }
    }
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }

    println!("Making two release keys: main (for every release) and backup (only if main is lost or leaks).");
    println!("Each is encrypted with its own passphrase. Use long ones, different from each other, and store");
    println!("them in your password manager: without its passphrase a key can't be used, by you or anyone.\n");
    let mut publics = Vec::new();
    for (name, path) in [("main", &main), ("backup", &backup)] {
        let passphrase = new_passphrase(name)?;
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|e| format!("random number generator: {e}"))?;
        write_key(path, &secret, passphrase)?;
        publics.push((name, release::public_key(&secret)));
        secret.zeroize();
        println!("  wrote {}\n", path.display());
    }

    let mut text = String::from("pub const PUBLIC_KEYS: &[[u8; 32]] = &[\n");
    for (name, public) in &publics {
        let bytes: Vec<String> = public.iter().map(|b| format!("0x{b:02x}")).collect();
        text += &format!("    // {name}: {}\n    [{}],\n", release::to_hex(public), bytes.join(", "));
    }
    text += "];\n";
    fs::write(dir.join("public-keys.txt"), &text)?;
    println!("Public keys (safe to share; they go into src/release.rs):\n\n{text}");
    println!("Also saved in {}.", dir.join("public-keys.txt").display());
    println!("\nNext: copy backup.key somewhere offline (a USB stick, or your password manager as a file),");
    println!("check the copy opens, then delete it from this Mac. Keep main.key here.");
    Ok(())
}

fn new_passphrase(name: &str) -> Result<SecretString> {
    loop {
        let first = rpassword::prompt_password(format!("Passphrase for the {name} key: "))?;
        if first.chars().count() < 12 {
            println!("  Use at least 12 characters.");
            continue;
        }
        let again = rpassword::prompt_password("Same passphrase again: ")?;
        if first != again {
            println!("  They don't match. Again.");
            continue;
        }
        return Ok(SecretString::from(first));
    }
}

fn write_key(path: &Path, secret: &[u8; 32], passphrase: SecretString) -> Result {
    let mut plain = format!("{KEY_HEADER}{}\n", release::to_hex(secret));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    let mut out = age::Encryptor::with_user_passphrase(passphrase).wrap_output(file)?;
    out.write_all(plain.as_bytes())?;
    out.finish()?.sync_all()?;
    plain.zeroize();
    Ok(())
}

fn read_key(path: &Path) -> Result<[u8; 32]> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let passphrase = SecretString::from(rpassword::prompt_password(format!("Passphrase for {}: ", path.display()))?);
    let decryptor = age::Decryptor::new_buffered(std::io::BufReader::new(file))?;
    let identity = age::scrypt::Identity::new(passphrase);
    let mut reader = decryptor.decrypt(std::iter::once(&identity as _)).map_err(|_| "wrong passphrase, or not a key file")?;
    let mut plain = String::new();
    reader.read_to_string(&mut plain)?;
    let hex = plain.strip_prefix(KEY_HEADER).ok_or("not a Lyra release key")?;
    let key = release::from_hex::<32>(hex).ok_or("damaged key file");
    plain.zeroize();
    Ok(key?)
}

// ---- pack ----

fn pack(app: Option<&Path>) -> Result {
    let app = app.map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/universal/Lyra.app"), Path::to_path_buf);
    let plist = fs::read_to_string(app.join("Contents/Info.plist"))
        .map_err(|_| format!("{} not found; build it first (scripts/release.sh does)", app.display()))?;
    if !plist.contains(&format!("<key>CFBundleShortVersionString</key><string>{VERSION}</string>")) {
        return Err(format!("{} isn't version {VERSION}; build it again", app.display()).into());
    }
    let dir = upload_dir();
    fs::create_dir_all(&dir)?;
    let out = dir.join(mac_asset_name());
    let gz = flate2::write::GzEncoder::new(fs::File::create(&out)?, flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    // file modes kept as 644/755, no owners, times or extended attributes
    tar.mode(tar::HeaderMode::Deterministic);
    tar.follow_symlinks(false);
    add_tree(&mut tar, &app, Path::new("Lyra.app"))?;
    tar.into_inner()?.finish()?.sync_all()?;
    println!("{}", out.display());
    Ok(())
}

/// Only folders and plain files: Lyra refuses archives with anything else.
fn add_tree<W: Write>(tar: &mut tar::Builder<W>, from: &Path, name: &Path) -> Result {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        tar.append_dir(name, from)?;
        let mut entries: Vec<_> = fs::read_dir(from)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            add_tree(tar, &entry.path(), &name.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        tar.append_path_with_name(from, name)?;
    } else {
        return Err(format!("{} is a link or special file; the app may only hold files and folders", from.display()).into());
    }
    Ok(())
}

// ---- sign ----

fn sign(level: &str, backup: bool) -> Result {
    let importance = Importance::parse(level).ok_or("the level must be normal, important, manual or hidden")?;
    let dir = upload_dir();
    let mut files = Vec::new();
    let mac = dir.join(mac_asset_name());
    if mac.exists() {
        let bytes = fs::read(&mac)?;
        files.push(Asset {
            platform: "macos".into(),
            name: mac_asset_name(),
            size: bytes.len() as u64,
            sha256: release::sha256_hex(&bytes),
        });
    }
    if files.is_empty() && importance.installable() {
        return Err(format!(
            "no download in {} to sign; run `pack` first, or use `manual` for a release without one",
            dir.display()
        )
        .into());
    }
    fs::create_dir_all(&dir)?;
    let manifest = Manifest { format: release::FORMAT, app: "lyra".into(), version: VERSION.into(), importance, files };
    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');

    let key_path = key_dir()?.join(if backup { "backup.key" } else { "main.key" });
    let mut secret = read_key(&key_path)?;
    let public = release::public_key(&secret);
    if !release::PUBLIC_KEYS.contains(&public) {
        secret.zeroize();
        return Err(format!(
            "this key ({}) isn't in PUBLIC_KEYS in src/release.rs, so Lyra wouldn't accept its signature",
            release::to_hex(&public)
        )
        .into());
    }
    let signature = release::sign(&bytes, &secret);
    secret.zeroize();

    // exactly the check Lyra makes, before anything is written
    release::verify(&bytes, signature.as_bytes(), release::PUBLIC_KEYS, VERSION)?;
    fs::write(dir.join(release::MANIFEST_NAME), &bytes)?;
    fs::write(dir.join(release::SIGNATURE_NAME), &signature)?;
    println!("Signed Lyra {VERSION} as {level} with the {} key.", if backup { "backup" } else { "main" });
    println!("Upload everything in {} to the GitHub release tagged {VERSION}:", dir.display());
    for entry in fs::read_dir(&dir)? {
        println!("  {}", entry?.file_name().to_string_lossy());
    }
    Ok(())
}

// ---- check ----

fn check() -> Result {
    let get = |name: &str, limit: u64| -> Result<Vec<u8>> {
        let url = format!("{REPO_URL}/releases/download/{VERSION}/{name}");
        let mut response = ureq::get(&url).call().map_err(|e| format!("{name}: {e}"))?;
        Ok(response.body_mut().with_config().limit(limit).read_to_vec()?)
    };
    let manifest = get(release::MANIFEST_NAME, release::MAX_MANIFEST_BYTES)?;
    let signature = get(release::SIGNATURE_NAME, 4096)?;
    let parsed = release::verify(&manifest, &signature, release::PUBLIC_KEYS, VERSION)?;
    println!("Manifest for {VERSION}: signature OK, importance {:?}.", parsed.importance);
    for file in &parsed.files {
        let bytes = get(&file.name, file.size + 1)?;
        let ok = bytes.len() as u64 == file.size && release::sha256_hex(&bytes) == file.sha256;
        println!("  {} ({}): {}", file.name, file.platform, if ok { "matches" } else { "DOES NOT MATCH" });
        if !ok {
            return Err("an uploaded file doesn't match the manifest".into());
        }
    }
    println!("Lyra will accept this release.");
    Ok(())
}
