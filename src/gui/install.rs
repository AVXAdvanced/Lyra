//! Installing an update from inside Lyra, then restarting into it.
//!
//! Only on macOS, and only in release builds running from an app bundle in a
//! folder the user can write to (normally /Applications). Everywhere else,
//! Update opens the release page as before.
//!
//! What happens, on a worker thread:
//!
//! 1. The release's manifest is downloaded again and its signature checked
//!    with the release keys built into this Lyra (`lyra::release`). Nothing
//!    saved on disk from earlier checks is trusted. Manual and hidden
//!    releases are refused here too, not only in the UI.
//! 2. The download for this platform goes to a staging folder next to the
//!    app, `.lyra-update-<random>`, on the same disk so the final step can be
//!    a rename. Its size and SHA-256 must match the manifest.
//! 3. The archive is unpacked into the staging folder. Only plain files and
//!    folders inside `Lyra.app/` are accepted: no links, no paths leading
//!    elsewhere, and a limit on the unpacked size.
//! 4. The new bundle must say it's Lyra, at the expected version.
//! 5. The running app is renamed into the staging folder and the new one is
//!    renamed into its place. If the second rename fails the first is undone,
//!    so there's always an app where the user left it.
//! 6. The staging folder (with the old app) is deleted, and a small shell
//!    waits for this Lyra to quit before opening the new one.
//!
//! Cancelling is possible until step 5.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use lyra::release;
use sha2::{Digest, Sha256};

use super::i18n::tr;
use super::updates::{self, ManifestError, Release};

/// Prefix of the staging folder next to the app.
const STAGING_PREFIX: &str = ".lyra-update-";
/// The bundle's folder name inside the archive.
const BUNDLE_NAME: &str = "Lyra.app";
const BUNDLE_ID: &str = "io.github.avxadvanced.lyra";
/// Refused before downloading if the manifest says more.
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
/// The unpacked app may not be bigger than this (a small archive can unpack
/// to a lot).
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
/// Leftover staging folders (from a crash or a cancelled update) older than
/// this are removed at startup. Newer ones may belong to another Lyra that's
/// updating right now.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// Where an update is, for the progress window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Preparing,
    Downloading { done: u64, total: u64 },
    Verifying,
    Installing,
}

#[derive(Debug)]
pub enum Error {
    Cancelled,
    /// Lyra can't write where it's installed; downloading by hand works.
    NotWritable,
    /// A sentence for the UI.
    Failed(String),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Failed(tr!("The update could not be installed: {}", e))
    }
}

/// Whether this Lyra can install updates by itself at all. Whether it can
/// write to its folder is only found out when it tries.
pub fn supported() -> bool {
    cfg!(all(target_os = "macos", not(debug_assertions))) && bundle_path().is_some()
}

/// The `.app` this Lyra runs from: the executable is `X.app/Contents/MacOS/lyra`.
fn bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let ok = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension().is_some_and(|e| e == "app");
    ok.then(|| bundle.to_path_buf())
}

/// Downloads, checks and installs `release` in place of the running app.
/// Returns the installed bundle, to be opened by [`relaunch`].
/// `prereleases` is the user's setting: a test version is only installed
/// when it's on, whatever the saved release says.
pub fn install(release: &Release, prereleases: bool, cancel: &AtomicBool, progress: &dyn Fn(Step)) -> Result<PathBuf, Error> {
    progress(Step::Preparing);
    let bundle = bundle_path().ok_or_else(|| Error::Failed(tr!("The installation location of Lyra could not be determined.")))?;
    let parent = bundle.parent().ok_or(Error::NotWritable)?.to_path_buf();

    // 1. the signed manifest, fetched again
    let agent = updates::agent();
    let manifest = match updates::fetch_manifest(&agent, &release.tag, &release.version) {
        Ok(m) => m,
        Err(ManifestError::Network(e)) => return Err(Error::Failed(e)),
        Err(ManifestError::Newer { .. }) => {
            return Err(Error::Failed(tr!("This update must be downloaded and installed manually.")));
        }
        Err(ManifestError::Blocked(_, why)) => {
            return Err(Error::Failed(tr!("The update was not installed because the signature could not be verified ({}).", why)));
        }
    };
    if !updates::is_newer(&manifest.version, env!("CARGO_PKG_VERSION")) {
        return Err(Error::Failed(tr!("This update is not newer than the installed version.")));
    }
    if updates::is_prerelease(&manifest.version) && !prereleases {
        return Err(Error::Failed(tr!("This update is a pre-release. To install pre-releases, turn on Include pre-releases in Update options.")));
    }
    if !manifest.importance.installable() {
        return Err(Error::Failed(tr!("This update must be downloaded and installed manually.")));
    }
    let asset = manifest
        .asset_for_this_platform()
        .ok_or_else(|| Error::Failed(tr!("This update does not include a download for this computer.")))?
        .clone();
    if asset.size > MAX_DOWNLOAD {
        return Err(Error::Failed(tr!("The update was not downloaded because the file is larger than expected.")));
    }
    let url = updates::asset_url(&release.tag, &asset.name)
        .ok_or_else(|| Error::Failed(tr!("The download for this update is not valid.")))?;

    // 2. download next to the app
    let mut staging = Staging::create(&parent)?;
    let archive = staging.path.join("update.tar.gz");
    download(&agent, &url, &archive, &asset, cancel, progress)?;

    replace(&bundle, &mut staging, &archive, &manifest.version, cancel, progress)?;

    // 6. the staging folder, with the old app, goes when `staging` drops;
    // this Lyra keeps running from the files it already has open
    Ok(bundle)
}

/// Steps 3 to 5: unpacks `archive` (in the staging folder), checks it, and
/// puts it in place of `bundle`. The old app ends up in the staging folder.
fn replace(
    bundle: &Path,
    staging: &mut Staging,
    archive: &Path,
    version: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(Step),
) -> Result<(), Error> {
    // 3. unpack
    progress(Step::Verifying);
    let unpacked = staging.path.join("new");
    unpack(archive, &unpacked, cancel)?;
    let new_bundle = unpacked.join(BUNDLE_NAME);

    // 4. is it Lyra, at that version?
    check_bundle(&new_bundle, version)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }

    // 5. swap
    progress(Step::Installing);
    let old = staging.path.join("old.app");
    fs::rename(bundle, &old)?;
    if let Err(e) = fs::rename(&new_bundle, bundle) {
        if fs::rename(&old, bundle).is_err() {
            // the only copy of the app is in the staging folder: keep it
            staging.keep = true;
            return Err(Error::Failed(tr!(
                "The update could not be installed, and the previous version of Lyra could not be restored. The previous version is located in {}.",
                old.display()
            )));
        }
        return Err(e.into());
    }
    refresh_launch_services(bundle);
    Ok(())
}

/// Opens `bundle` once this process has quit. The caller quits right after.
pub fn relaunch(bundle: &Path) -> io::Result<()> {
    use std::process::{Command, Stdio};
    // Waits up to 30 s for this Lyra to exit, so two never run at once. The
    // paths are passed as arguments, never pasted into the script.
    const SCRIPT: &str = r#"i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 150 ]; do sleep 0.2; i=$((i+1)); done; exec /usr/bin/open "$2""#;
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "sh"])
        .arg(std::process::id().to_string())
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Removes staging folders left next to the app by an update that never
/// finished. Runs at startup.
pub fn clean_up() {
    if !supported() {
        return;
    }
    let Some(parent) = bundle_path().and_then(|b| b.parent().map(Path::to_path_buf)) else { return };
    let Ok(entries) = fs::read_dir(&parent) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(STAGING_PREFIX) {
            continue;
        }
        // a real folder, not a link to somewhere else
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        let old = meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age > STALE_AFTER);
        // one holding an app is kept: it may be the only copy (see `install`)
        if meta.is_dir() && old && !entry.path().join("old.app").exists() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The staging folder; removed with everything in it when dropped, unless
/// `keep` is set.
struct Staging {
    path: PathBuf,
    keep: bool,
}

impl Staging {
    fn create(parent: &Path) -> Result<Self, Error> {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|_| Error::Failed(tr!("The update could not be installed.")))?;
        let path = parent.join(format!("{STAGING_PREFIX}{}", release::to_hex(&random)));
        match fs::create_dir(&path) {
            Ok(()) => Ok(Self { path, keep: false }),
            Err(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => {
                Err(Error::NotWritable)
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn download(
    agent: &ureq::Agent,
    url: &str,
    to: &Path,
    asset: &release::Asset,
    cancel: &AtomicBool,
    progress: &dyn Fn(Step),
) -> Result<(), Error> {
    let lost = || Error::Failed(tr!("The download was interrupted. Check your internet connection and try again."));
    let mut response = agent.get(url).call().map_err(|_| lost())?;
    // one byte more than expected is enough to know it's wrong
    let mut body = response.body_mut().with_config().limit(asset.size + 1).reader();
    let mut file = File::create(to)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut reported = Instant::now() - Duration::from_secs(1);
    progress(Step::Downloading { done: 0, total: asset.size });
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = body.read(&mut buf).map_err(|_| lost())?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > asset.size {
            return Err(Error::Failed(tr!("The update was not installed because the download does not match the signed release.")));
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])?;
        if reported.elapsed() >= Duration::from_millis(80) {
            reported = Instant::now();
            progress(Step::Downloading { done, total: asset.size });
        }
    }
    progress(Step::Downloading { done, total: asset.size });
    file.sync_all()?;
    if done != asset.size || release::to_hex(&hasher.finalize()) != asset.sha256.to_ascii_lowercase() {
        return Err(Error::Failed(tr!("The update was not installed because the download does not match the signed release.")));
    }
    Ok(())
}

/// Unpacks a `.tar.gz` holding `Lyra.app/` into `dest`. Anything else in it
/// stops the update.
fn unpack(archive: &Path, dest: &Path, cancel: &AtomicBool) -> Result<(), Error> {
    let bad = || Error::Failed(tr!("The update was not installed because the archive does not contain Lyra."));
    fs::create_dir(dest)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    tar.set_preserve_permissions(false);
    tar.set_unpack_xattrs(false);
    tar.set_overwrite(false);
    let mut total = 0u64;
    for entry in tar.entries().map_err(|_| bad())? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut entry = entry.map_err(|_| bad())?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(bad());
        }
        let path = entry.path().map_err(|_| bad())?.into_owned();
        let mut parts = path.components();
        if parts.next() != Some(Component::Normal(BUNDLE_NAME.as_ref())) || !parts.all(|c| matches!(c, Component::Normal(_))) {
            return Err(bad());
        }
        total += entry.size();
        if total > MAX_UNPACKED {
            return Err(bad());
        }
        if !entry.unpack_in(dest).map_err(|_| bad())? {
            return Err(bad());
        }
    }
    Ok(())
}

fn check_bundle(bundle: &Path, version: &str) -> Result<(), Error> {
    let bad = || Error::Failed(tr!("The update was not installed because the archive does not contain Lyra."));
    let plist = fs::read_to_string(bundle.join("Contents/Info.plist")).map_err(|_| bad())?;
    let says = |key: &str, value: &str| plist.contains(&format!("<key>{key}</key><string>{value}</string>"));
    if !says("CFBundleIdentifier", BUNDLE_ID) || !says("CFBundleShortVersionString", version) {
        return Err(bad());
    }
    let exe = fs::symlink_metadata(bundle.join("Contents/MacOS/lyra")).map_err(|_| bad())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !exe.is_file() || exe.permissions().mode() & 0o111 == 0 {
            return Err(bad());
        }
    }
    #[cfg(not(unix))]
    if !exe.is_file() {
        return Err(bad());
    }
    Ok(())
}

/// Tells macOS the app changed, so Finder and the Dock show its new icon and
/// version. Best effort.
fn refresh_launch_services(bundle: &Path) {
    let _ = File::open(bundle).and_then(|f| f.set_modified(SystemTime::now()));
    let _ = std::process::Command::new(
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
    )
    .arg("-f")
    .arg(bundle)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(dir: &Path, build: impl FnOnce(&mut tar::Builder<flate2::write::GzEncoder<File>>)) -> PathBuf {
        let path = dir.join("a.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        build(&mut b);
        b.into_inner().unwrap().finish().unwrap();
        path
    }

    fn add_file(b: &mut tar::Builder<flate2::write::GzEncoder<File>>, path: &str, data: &[u8], mode: u32) {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(mode);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        b.append_data(&mut h, path, data).unwrap();
    }

    fn plist(version: &str) -> String {
        format!(
            "<dict>\n    <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>\n    <key>CFBundleShortVersionString</key><string>{version}</string>\n</dict>"
        )
    }

    #[test]
    fn unpacks_and_accepts_a_lyra_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| {
            add_file(b, "Lyra.app/Contents/Info.plist", plist("0.9.0").as_bytes(), 0o644);
            add_file(b, "Lyra.app/Contents/MacOS/lyra", b"binary", 0o755);
        });
        let dest = dir.path().join("out");
        unpack(&a, &dest, &AtomicBool::new(false)).unwrap();
        let bundle = dest.join(BUNDLE_NAME);
        check_bundle(&bundle, "0.9.0").unwrap();
        assert!(check_bundle(&bundle, "0.9.1").is_err());
    }

    /// Unpack, check and swap, on a stand-in for the installed app.
    #[test]
    fn replaces_the_app_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("My Lyra.app");
        fs::create_dir_all(installed.join("Contents/MacOS")).unwrap();
        fs::write(installed.join("Contents/Info.plist"), plist("0.1.0")).unwrap();

        let mut staging = Staging::create(dir.path()).unwrap();
        let a = archive(&staging.path, |b| {
            add_file(b, "Lyra.app/Contents/Info.plist", plist("0.9.0").as_bytes(), 0o644);
            add_file(b, "Lyra.app/Contents/MacOS/lyra", b"binary", 0o755);
        });
        replace(&installed, &mut staging, &a, "0.9.0", &AtomicBool::new(false), &|_| {}).unwrap();
        // the user's name for the app is kept
        assert!(fs::read_to_string(installed.join("Contents/Info.plist")).unwrap().contains("0.9.0"));
        assert!(staging.path.join("old.app/Contents/Info.plist").exists());
        let staged = staging.path.clone();
        drop(staging);
        assert!(!staged.exists());
    }

    /// A download for the wrong version leaves the installed app alone.
    #[test]
    fn wrong_version_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("Lyra.app");
        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("marker"), "old").unwrap();
        let mut staging = Staging::create(dir.path()).unwrap();
        let a = archive(&staging.path, |b| {
            add_file(b, "Lyra.app/Contents/Info.plist", plist("0.8.0").as_bytes(), 0o644);
            add_file(b, "Lyra.app/Contents/MacOS/lyra", b"binary", 0o755);
        });
        assert!(replace(&installed, &mut staging, &a, "0.9.0", &AtomicBool::new(false), &|_| {}).is_err());
        assert_eq!(fs::read_to_string(installed.join("marker")).unwrap(), "old");
    }

    /// An archive made by `cargo run --example release -- pack`, checked
    /// like a download: `LYRA_TEST_ARCHIVE=path LYRA_TEST_VERSION=x.y.z
    /// cargo test --bin lyra packed_archive -- --ignored`.
    #[test]
    #[ignore = "needs an archive from the release tool"]
    fn packed_archive() {
        let archive = PathBuf::from(std::env::var("LYRA_TEST_ARCHIVE").unwrap());
        let version = std::env::var("LYRA_TEST_VERSION").unwrap();
        let dir = tempfile::tempdir().unwrap();
        unpack(&archive, &dir.path().join("out"), &AtomicBool::new(false)).unwrap();
        check_bundle(&dir.path().join("out").join(BUNDLE_NAME), &version).unwrap();
    }

    /// Windows has no executable bit to check.
    #[cfg(unix)]
    #[test]
    fn refuses_a_bundle_without_a_runnable_binary() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| {
            add_file(b, "Lyra.app/Contents/Info.plist", plist("0.9.0").as_bytes(), 0o644);
            add_file(b, "Lyra.app/Contents/MacOS/lyra", b"binary", 0o644);
        });
        let dest = dir.path().join("out");
        unpack(&a, &dest, &AtomicBool::new(false)).unwrap();
        assert!(check_bundle(&dest.join(BUNDLE_NAME), "0.9.0").is_err());
    }

    #[test]
    fn refuses_anything_outside_the_bundle() {
        for path in ["Other.app/x", "x", "Lyra.app/../x"] {
            let dir = tempfile::tempdir().unwrap();
            let a = archive(dir.path(), |b| {
                // `append_data` refuses `..`, so write the name by hand
                let mut h = tar::Header::new_gnu();
                h.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
                h.set_size(1);
                h.set_mode(0o644);
                h.set_entry_type(tar::EntryType::Regular);
                h.set_cksum();
                b.append(&h, &b"x"[..]).unwrap();
            });
            assert!(unpack(&a, &dir.path().join("out"), &AtomicBool::new(false)).is_err(), "{path}");
            assert!(!dir.path().join("x").exists());
        }
    }

    #[test]
    fn refuses_links() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            h.set_mode(0o777);
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_cksum();
            b.append_link(&mut h, "Lyra.app/Contents", "/etc").unwrap();
        });
        assert!(unpack(&a, &dir.path().join("out"), &AtomicBool::new(false)).is_err());
    }
}
