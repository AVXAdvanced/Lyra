//! Release keys and signed update manifests, for the maintainer.
//!
//!     cargo run --example release -- keygen
//!     cargo run --example release -- pack mac path/to/Lyra.app
//!     cargo run --example release -- pack win path/to/lyra.exe
//!     cargo run --example release -- pack lin path/to/lyra
//!     cargo run --example release -- sign normal|important|manual|hidden [unstable] [--backup]
//!     cargo run --example release -- check
//!
//! `scripts/release.sh` runs `pack` and `sign` after building; see the
//! "Releases" section of the README.
//!
//! - `keygen` makes the main and backup release keys, each encrypted with its
//!   own passphrase, in `~/.lyra-release/`, and prints their public halves for
//!   `PUBLIC_KEYS` in `src/release.rs`. It never overwrites a key.
//! - `pack` turns a build into the download Lyra installs from, in
//!   `target/release-upload/<version>/`: `Lyra-<version>-macos.tar.gz` from
//!   the universal app (the same one that goes into the disk image),
//!   `Lyra.exe`, or `Lyra-<version>-linux-x64.tar.gz` with the program, its
//!   icon and `scripts/linux/`. It works on every system, for all three.
//! - `sign` writes the manifest for everything in that folder and signs it
//!   with the main key (or the backup key, with `--backup`). It asks for the
//!   key's passphrase; the key is only ever decrypted in memory. `unstable`
//!   says the files are unstable builds, which has to agree with flags.toml.
//! - `check` downloads the manifest, signature and files from the published
//!   GitHub release and checks them exactly as Lyra would.
//!
//! With `--force` at the end, what `pack` and `sign` check is only a warning.
//!
//! The private keys must never be committed, uploaded or shared. Only the
//! public halves go into the code.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use lyra::release::{self, Asset, Importance, Manifest};
use lyra::SecretString;
use zeroize::Zeroize;

/// The switches in flags.toml.
#[allow(dead_code)] // not all of them matter here
mod flags {
    include!(concat!(env!("OUT_DIR"), "/flags.rs"));
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO_URL: &str = "https://github.com/AVXAdvanced/Lyra";
/// Inside each encrypted key file, before the key, so a wrong file is
/// recognised as such.
const KEY_HEADER: &str = "lyra release key v1\n";

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `--force` was given.
static FORCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// For checks: an error, or just a warning with `--force`.
fn refuse(why: impl std::fmt::Display) -> Result {
    if FORCE.get().is_none() {
        return Err(why.to_string().into());
    }
    eprintln!("release: ignored because of --force: {why}");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(args.first(), Some(&("pack" | "sign"))) && args.last() == Some(&"--force") {
        args.pop();
        let _ = FORCE.set(());
    }
    let result = match args.as_slice() {
        ["keygen"] => keygen(),
        ["pack", "mac", app] => pack_mac(Path::new(app)),
        ["pack", "win", exe] => pack_win(Path::new(exe)),
        ["pack", "lin", program] => pack_linux(Path::new(program)),
        ["sign", level] => sign(level, false, false),
        ["sign", level, "--backup"] => sign(level, false, true),
        ["sign", level, "unstable"] => sign(level, true, false),
        ["sign", level, "unstable", "--backup"] => sign(level, true, true),
        ["check"] => check(),
        _ => {
            eprintln!("usage: cargo run --example release -- keygen | pack <mac|win|lin> <build> [--force] | sign <normal|important|manual|hidden> [unstable] [--backup] [--force] | check");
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

/// The path in the upload folder of what Lyra updates itself from on `platform`.
fn download_path(platform: &str) -> Result<PathBuf> {
    let (_, name) = release::downloads(VERSION).into_iter().find(|(p, _)| *p == platform).ok_or("unknown platform")?;
    let dir = upload_dir();
    fs::create_dir_all(&dir)?;
    Ok(dir.join(name))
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
    println!("check the copy opens, then delete it from this computer. Keep main.key here.");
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

type Archive = tar::Builder<flate2::write::GzEncoder<fs::File>>;

/// Writes a `.tar.gz`: complete, or not at all.
fn write_archive(out: &Path, fill: impl FnOnce(&mut Archive) -> Result) -> Result {
    let part = out.with_extension("part");
    let gz = flate2::write::GzEncoder::new(fs::File::create(&part)?, flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    fill(&mut tar)?;
    tar.into_inner()?.finish()?.sync_all()?;
    fs::rename(&part, out)?;
    println!("{}", out.display());
    Ok(())
}

fn pack_mac(app: &Path) -> Result {
    let plist = fs::read_to_string(app.join("Contents/Info.plist"))
        .map_err(|_| format!("{} not found; build it first (scripts/release.sh does)", app.display()))?;
    if !plist.contains(&format!("<key>CFBundleShortVersionString</key><string>{VERSION}</string>")) {
        refuse(format_args!("{} isn't version {VERSION}; build it again", app.display()))?;
    }
    write_archive(&download_path("macos")?, |tar| add_tree(tar, app, "Lyra.app"))
}

fn pack_linux(program: &Path) -> Result {
    let program = fs::read(program).map_err(|e| format!("{}: {e}", program.display()))?;
    if !program.starts_with(b"\x7fELF") {
        refuse("that isn't a Linux program")?;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    write_archive(&download_path("linux-x64")?, |tar| {
        add_dir(tar, "Lyra")?;
        add_file(tar, "Lyra/lyra", &program, true)?;
        // Git on Windows may have checked these out with Windows line ends,
        // which a shell on Linux doesn't take
        for (name, runnable) in [("install.sh", true), ("lyra.desktop", false)] {
            let text = fs::read_to_string(root.join("scripts/linux").join(name))?.replace("\r\n", "\n");
            add_file(tar, &format!("Lyra/{name}"), text.as_bytes(), runnable)?;
        }
        let icon = if flags::UNSTABLE { "assets/lyra_win_lin_unstable.svg" } else { "assets/lyra_win_lin.svg" };
        add_file(tar, "Lyra/lyra.svg", &fs::read(root.join(icon))?, false)?;
        add_file(tar, "Lyra/LICENSE", &fs::read(root.join("LICENSE"))?, false)
    })
}

fn pack_win(exe: &Path) -> Result {
    let program = fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    if !program.starts_with(b"MZ") {
        refuse("that isn't a Windows program")?;
    }
    let out = download_path("windows-x64")?;
    fs::write(&out, program)?;
    println!("{}", out.display());
    Ok(())
}

/// The same on every system: no owners or times, and modes that don't come
/// from the disk, since Windows has none.
fn header(kind: tar::EntryType, size: u64, mode: u32) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(mode);
    header.set_mtime(1_000_000_000);
    header
}

fn add_dir(tar: &mut Archive, name: &str) -> Result {
    Ok(tar.append_data(&mut header(tar::EntryType::Directory, 0, 0o755), format!("{name}/"), std::io::empty())?)
}

fn add_file(tar: &mut Archive, name: &str, data: &[u8], runnable: bool) -> Result {
    let mode = if runnable { 0o755 } else { 0o644 };
    Ok(tar.append_data(&mut header(tar::EntryType::Regular, data.len() as u64, mode), name, data)?)
}

/// Only folders and plain files: Lyra refuses archives with anything else.
fn add_tree(tar: &mut Archive, from: &Path, name: &str) -> Result {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        add_dir(tar, name)?;
        let mut entries: Vec<_> = fs::read_dir(from)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let file_name = entry.file_name();
            let file_name = file_name.to_str().ok_or("a file name in the app isn't Unicode")?;
            add_tree(tar, &entry.path(), &format!("{name}/{file_name}"))?;
        }
        Ok(())
    } else if meta.is_file() {
        // the program is the only thing in the bundle that's run
        add_file(tar, name, &fs::read(from)?, name.ends_with("/Contents/MacOS/lyra"))
    } else {
        Err(format!("{} is a link or special file; the app may only hold files and folders", from.display()).into())
    }
}

// ---- sign ----

fn sign(level: &str, unstable: bool, backup: bool) -> Result {
    if unstable != flags::UNSTABLE {
        refuse(format_args!("flags.toml says `unstable = {}`, which doesn't agree with this command", flags::UNSTABLE))?;
    }
    let importance = Importance::parse(level).ok_or("the level must be normal, important, manual or hidden")?;
    let dir = upload_dir();
    let mut files = Vec::new();
    for (platform, name) in release::downloads(VERSION) {
        let path = dir.join(&name);
        if path.exists() {
            let bytes = fs::read(&path)?;
            files.push(Asset {
                platform: platform.into(),
                name,
                size: bytes.len() as u64,
                sha256: release::sha256_hex(&bytes),
                unstable,
            });
        }
    }
    if files.is_empty() && importance.installable() {
        refuse(format_args!(
            "no download in {} to sign; run `pack` first, or use `manual` for a release without one",
            dir.display()
        ))?;
    }
    fs::create_dir_all(&dir)?;
    let manifest = Manifest { format: release::FORMAT, app: "lyra".into(), version: VERSION.into(), importance, files };
    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');

    let key_path = key_dir()?.join(if backup { "backup.key" } else { "main.key" });
    let mut secret = read_key(&key_path)?;
    let public = release::public_key(&secret);
    if !release::PUBLIC_KEYS.contains(&public) {
        let refused = refuse(format_args!(
            "this key ({}) isn't in PUBLIC_KEYS in src/release.rs, so Lyra won't accept its signature",
            release::to_hex(&public)
        ));
        if refused.is_err() {
            secret.zeroize();
            return refused;
        }
    }
    let signature = release::sign(&bytes, &secret);
    secret.zeroize();

    // exactly the check Lyra makes, before anything is written
    if let Err(e) = release::verify(&bytes, signature.as_bytes(), release::PUBLIC_KEYS, VERSION) {
        refuse(format_args!("Lyra won't accept this release: {e}"))?;
    }
    fs::write(dir.join(release::MANIFEST_NAME), &bytes)?;
    fs::write(dir.join(release::SIGNATURE_NAME), &signature)?;
    println!("Signed as {level}{} with the {} key.", if unstable { ", unstable," } else { "" }, if backup { "backup" } else { "main" });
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
    println!("Manifest for {VERSION}: signature OK, importance {:?}, {}.", parsed.importance, if parsed.is_unstable() { "unstable" } else { "stable" });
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
