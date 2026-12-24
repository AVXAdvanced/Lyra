//! Installing an update from inside Lyra, then restarting into it.
//!
//! Only in release builds, on systems that releases are made for, and in a
//! folder the user can write to. Everywhere else, Update opens the release
//! page. What gets replaced is the app bundle on macOS (normally in
//! /Applications), and Lyra's one executable file on Windows and Linux.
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
//! 3. An archive (macOS, Linux) is unpacked into the staging folder. Only
//!    plain files and folders inside its one top folder are accepted: no
//!    links, no paths leading elsewhere, and a limit on the unpacked size.
//!    On Windows the download is the program itself.
//! 4. The new version must be Lyra, at the expected version, and able to run
//!    here: it's started once with `--self-test`, which only makes it say so.
//! 5. The running app is renamed into the staging folder and the new one is
//!    renamed into its place. If the second rename fails the first is undone,
//!    so there's always an app where the user left it. (Windows doesn't let
//!    a running program be replaced or deleted, but does let it be renamed.)
//! 6. The previous version, from the staging folder, waits for this Lyra to
//!    quit and opens the new one. It stays until the new one has shown that
//!    it works, and otherwise offers to go back (see `rollback`).
//!
//! Cancelling is possible until step 5.

use std::fs::{self, File};
use std::io::{self, Read, Write};
#[cfg(not(windows))]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lyra::release;
use sha2::{Digest, Sha256};

use super::i18n::tr;
use super::rollback::{self, Pending};
use super::updates::{self, ManifestError, Release};

/// Prefix of the staging folder next to the app.
pub const STAGING_PREFIX: &str = ".lyra-update-";
/// What the download is saved as. On Windows it's run as it is, and must not
/// be called anything with "update" or "setup": Windows can take a program
/// by such a name for an installer and ask for administrator rights.
const DOWNLOAD_NAME: &str = if cfg!(windows) { "new.exe" } else { "update.tar.gz" };
/// The archive's one top folder: the app itself on macOS, and on Linux a
/// folder with the program, its icon and its menu entry.
#[cfg(not(windows))]
const ARCHIVE_ROOT: &str = if cfg!(target_os = "macos") { "Lyra.app" } else { "Lyra" };
#[cfg(target_os = "macos")]
const BUNDLE_ID: &str = "io.github.avxadvanced.lyra";
/// Refused before downloading if the manifest says more.
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
/// The unpacked app may not be bigger than this (a small archive can unpack
/// to a lot).
#[cfg(not(windows))]
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
/// How long the new version may take to answer the self-test. Usually no
/// time at all, but macOS and virus scanners look at new programs first.
const SELF_TEST_TIMEOUT: Duration = Duration::from_secs(60);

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
    cfg!(not(debug_assertions)) && release::platform().is_some() && installed_app().is_some()
}

/// What an update replaces: the `.app` this Lyra runs from (the executable
/// is `X.app/Contents/MacOS/lyra`).
#[cfg(target_os = "macos")]
pub fn installed_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let ok = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension().is_some_and(|e| e == "app");
    ok.then(|| bundle.to_path_buf())
}

/// What an update replaces: this executable, wherever links to it lead.
#[cfg(not(target_os = "macos"))]
pub fn installed_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // on Windows that would only turn it into a `\\?\` path
    if cfg!(windows) { Some(exe) } else { exe.canonicalize().ok() }
}

/// The program to run in an installed (or staged) app.
pub fn executable(app: &Path) -> PathBuf {
    if cfg!(target_os = "macos") { app.join("Contents/MacOS/lyra") } else { app.to_path_buf() }
}

/// A finished update: the new version is in place, the previous one in the
/// staging folder.
pub struct Installed {
    staging: PathBuf,
}

/// Downloads, checks and installs `release` in place of the running app.
/// [`relaunch`] then opens it.
/// `prereleases` is the user's setting: a test version is only installed
/// when it's on, whatever the saved release says.
pub fn install(release: &Release, prereleases: bool, cancel: &AtomicBool, progress: &dyn Fn(Step)) -> Result<Installed, Error> {
    progress(Step::Preparing);
    let app = installed_app().ok_or_else(|| Error::Failed(tr!("The installation location of Lyra could not be determined.")))?;
    let parent = app.parent().ok_or(Error::NotWritable)?.to_path_buf();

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
    let file = staging.path.join(DOWNLOAD_NAME);
    download(&agent, &url, &file, &asset, cancel, progress)?;

    replace(&app, &mut staging, &file, &manifest.version, cancel, progress)?;

    // this Lyra keeps running from the files it already has open
    Ok(Installed { staging: staging.path.clone() })
}

/// Steps 3 to 5: takes the new version out of `file` (the download, in the
/// staging folder), checks it, and puts it in place of `app`. The old app
/// ends up in the staging folder, which is kept from then on.
fn replace(
    app: &Path,
    staging: &mut Staging,
    file: &Path,
    version: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(Step),
) -> Result<(), Error> {
    // 3. unpack
    progress(Step::Verifying);
    let new = staged_app(&staging.path, file, cancel)?;

    // 4. is it Lyra, at that version, and does it run?
    check_app(&new, version)?;
    self_test(&new, version, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }

    // 5. swap
    progress(Step::Installing);
    let name = app.file_name().and_then(|n| n.to_str());
    let name = name.ok_or_else(|| Error::Failed(tr!("The installation location of Lyra could not be determined.")))?;
    Pending { from: env!("CARGO_PKG_VERSION").into(), to: version.into(), app: name.into() }.save(&staging.path)?;
    let old = staging.path.join(rollback::OLD);
    rename(app, &old)?;
    if let Err(e) = rename(&new, app) {
        if rename(&old, app).is_err() {
            // the only copy of the app is in the staging folder: keep it
            staging.keep = true;
            return Err(Error::Failed(tr!(
                "The update could not be installed, and the previous version of Lyra could not be restored. The previous version is located in {}.",
                old.display()
            )));
        }
        return Err(e.into());
    }
    // from here on it's up to `rollback`
    staging.keep = true;
    let _ = fs::remove_file(file);
    refresh(app);
    Ok(())
}

/// The new version, ready to be moved into place.
#[cfg(not(windows))]
fn staged_app(staging: &Path, archive: &Path, cancel: &AtomicBool) -> Result<PathBuf, Error> {
    let unpacked = staging.join("new");
    unpack(archive, &unpacked, ARCHIVE_ROOT, cancel)?;
    let root = unpacked.join(ARCHIVE_ROOT);
    Ok(if cfg!(target_os = "macos") { root } else { root.join("lyra") })
}

#[cfg(windows)]
fn staged_app(_staging: &Path, file: &Path, _cancel: &AtomicBool) -> Result<PathBuf, Error> {
    Ok(file.to_path_buf())
}

/// Runs the new version just long enough for it to say which one it is.
/// That it's genuine has been checked by now.
fn self_test(app: &Path, version: &str, cancel: &AtomicBool) -> Result<(), Error> {
    let broken = |why: String| {
        eprintln!("lyra: the self-test of version {version} failed: {why}");
        Error::Failed(tr!("The update was not installed because the new version could not run on this computer."))
    };
    let mut command = Command::new(executable(app));
    command.arg(rollback::SELF_TEST_ARG).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|e| broken(e.to_string()))?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if cancel.load(Ordering::Relaxed) || start.elapsed() > SELF_TEST_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if cancel.load(Ordering::Relaxed) { Error::Cancelled } else { broken("no answer".into()) });
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(broken(e.to_string())),
        }
    };
    let mut answer = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(1024).read_to_string(&mut answer);
    }
    if !status.success() || answer.trim() != rollback::self_test_answer(version) {
        return Err(broken(format!("{status}, answered {answer:?}")));
    }
    Ok(())
}

/// Renames a file or folder on the same disk. Virus scanners on Windows hold
/// on to new programs for a moment, so there it's tried for a few seconds.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = if cfg!(windows) { 20 } else { 1 };
    loop {
        tries -= 1;
        match fs::rename(from, to) {
            Err(e) if tries > 0 && e.kind() != io::ErrorKind::NotFound => thread::sleep(Duration::from_millis(250)),
            result => return result,
        }
    }
}

/// Opens the new version once this process has quit, and stays around to see
/// whether it works. The caller quits right after.
pub fn relaunch(installed: &Installed) -> io::Result<()> {
    rollback::start_watcher(&installed.staging)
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

/// Unpacks a `.tar.gz` holding the folder `root` into `dest`. Anything else
/// in it stops the update.
#[cfg(not(windows))]
fn unpack(archive: &Path, dest: &Path, root: &str, cancel: &AtomicBool) -> Result<(), Error> {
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
        if parts.next() != Some(Component::Normal(root.as_ref())) || !parts.all(|c| matches!(c, Component::Normal(_))) {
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

/// Whether `app` looks like Lyra, before it's run. On macOS its bundle has to
/// name the version, too; elsewhere the self-test is the first to say.
fn check_app(app: &Path, version: &str) -> Result<(), Error> {
    let bad = || Error::Failed(tr!("The update was not installed because the archive does not contain Lyra."));
    #[cfg(target_os = "macos")]
    {
        let plist = fs::read_to_string(app.join("Contents/Info.plist")).map_err(|_| bad())?;
        let says = |key: &str, value: &str| plist.contains(&format!("<key>{key}</key><string>{value}</string>"));
        if !says("CFBundleIdentifier", BUNDLE_ID) || !says("CFBundleShortVersionString", version) {
            return Err(bad());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = version;
    let exe = fs::symlink_metadata(executable(app)).map_err(|_| bad())?;
    #[cfg(unix)]
    let runnable = std::os::unix::fs::PermissionsExt::mode(&exe.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let runnable = true;
    if exe.is_file() && runnable { Ok(()) } else { Err(bad()) }
}

/// Tells macOS the app changed, so Finder and the Dock show its new icon and
/// version. Best effort.
#[cfg(target_os = "macos")]
pub fn refresh(app: &Path) {
    let _ = File::open(app).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    let _ = Command::new(
        "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister",
    )
    .arg("-f")
    .arg(app)
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status();
}

#[cfg(not(target_os = "macos"))]
pub fn refresh(_app: &Path) {}

// The archives these make hold shell scripts for programs, so not on Windows.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    type Builder = tar::Builder<flate2::write::GzEncoder<File>>;

    fn archive(dir: &Path, build: impl FnOnce(&mut Builder)) -> PathBuf {
        let path = dir.join("a.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        build(&mut b);
        b.into_inner().unwrap().finish().unwrap();
        path
    }

    fn add_file(b: &mut Builder, path: &str, data: &[u8], mode: u32) {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(mode);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        b.append_data(&mut h, path, data).unwrap();
    }

    /// Adds a stand-in for Lyra: a script, the way this system's release
    /// holds the program.
    fn add_app(b: &mut Builder, version: &str, script: &str, mode: u32) {
        if cfg!(target_os = "macos") {
            add_file(b, "Lyra.app/Contents/Info.plist", plist(version).as_bytes(), 0o644);
            add_file(b, "Lyra.app/Contents/MacOS/lyra", script.as_bytes(), mode);
        } else {
            add_file(b, "Lyra/lyra", script.as_bytes(), mode);
            add_file(b, "Lyra/lyra.desktop", b"", 0o644);
        }
    }

    fn plist(version: &str) -> String {
        format!(
            "<dict>\n    <key>CFBundleIdentifier</key><string>io.github.avxadvanced.lyra</string>\n    <key>CFBundleShortVersionString</key><string>{version}</string>\n</dict>"
        )
    }

    /// Answers the self-test as `version`.
    fn working(version: &str) -> String {
        format!("#!/bin/sh\n[ \"$1\" = --self-test ] && echo 'lyra {version}'\n")
    }

    /// Updates a stand-in for the installed app with one that says it's
    /// `version` and runs `script`. Returns what's installed afterwards.
    fn update_to(version: &str, script: &str, expected: &str) -> (Result<(), Error>, String, tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("My Lyra");
        fs::create_dir_all(executable(&installed).parent().unwrap()).unwrap();
        fs::write(executable(&installed), "old").unwrap();
        let mut staging = Staging::create(dir.path()).unwrap();
        let path = staging.path.clone();
        let a = archive(&path, |b| add_app(b, version, script, 0o755));
        let result = replace(&installed, &mut staging, &a, expected, &AtomicBool::new(false), &|_| {});
        drop(staging);
        (result, fs::read_to_string(executable(&installed)).unwrap(), dir, path)
    }

    #[test]
    fn unpacks_and_accepts_lyra() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| add_app(b, "0.9.0", &working("0.9.0"), 0o755));
        let app = staged_app(dir.path(), &a, &AtomicBool::new(false)).unwrap();
        check_app(&app, "0.9.0").unwrap();
        self_test(&app, "0.9.0", &AtomicBool::new(false)).unwrap();
        #[cfg(target_os = "macos")]
        assert!(check_app(&app, "0.9.1").is_err());
        assert!(self_test(&app, "0.9.1", &AtomicBool::new(false)).is_err());
    }

    /// Unpack, check and swap. The previous version is kept until the new
    /// one has shown that it works.
    #[test]
    fn replaces_the_app_and_keeps_the_previous_one() {
        let (result, installed, _dir, staging) = update_to("0.9.0", &working("0.9.0"), "0.9.0");
        result.unwrap();
        // the user's name for the app is kept
        assert_eq!(installed, working("0.9.0"));
        assert_eq!(fs::read_to_string(executable(&staging.join(rollback::OLD))).unwrap(), "old");
        assert!(!staging.join("a.tar.gz").exists());
        let pending: Pending = serde_json::from_slice(&fs::read(staging.join("update.json")).unwrap()).unwrap();
        assert_eq!(pending, Pending { from: env!("CARGO_PKG_VERSION").into(), to: "0.9.0".into(), app: "My Lyra".into() });
    }

    /// The wrong version, or one that doesn't run here, leaves the installed
    /// app alone and nothing behind.
    #[test]
    fn a_bad_download_changes_nothing() {
        for (version, script) in [
            ("0.8.0", working("0.8.0")),
            ("0.9.0", working("0.8.0")),
            ("0.9.0", "#!/bin/sh\necho 'lyra 0.9.0'; exit 1\n".into()),
            ("0.9.0", "#!/bin/sh\nkill -SEGV $$\n".into()),
            ("0.9.0", "#!/nonexistent/interpreter\n".into()),
            ("0.9.0", "not a program".into()),
        ] {
            let (result, installed, _dir, staging) = update_to(version, &script, "0.9.0");
            assert!(matches!(result, Err(Error::Failed(_))), "{script}");
            assert_eq!(installed, "old");
            assert!(!staging.exists());
        }
    }

    #[test]
    fn a_hanging_self_test_can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| add_app(b, "0.9.0", "#!/bin/sh\nexec sleep 30\n", 0o755));
        let app = staged_app(dir.path(), &a, &AtomicBool::new(false)).unwrap();
        assert!(matches!(self_test(&app, "0.9.0", &AtomicBool::new(true)), Err(Error::Cancelled)));
    }

    /// An archive made by `cargo run --example release -- pack` for this
    /// system, checked like a download: `LYRA_TEST_ARCHIVE=path
    /// LYRA_TEST_VERSION=x.y.z cargo test --bin lyra packed_archive -- --ignored`.
    #[test]
    #[ignore = "needs an archive from the release tool"]
    fn packed_archive() {
        let archive = PathBuf::from(std::env::var("LYRA_TEST_ARCHIVE").unwrap());
        let version = std::env::var("LYRA_TEST_VERSION").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app = staged_app(dir.path(), &archive, &AtomicBool::new(false)).unwrap();
        check_app(&app, &version).unwrap();
        self_test(&app, &version, &AtomicBool::new(false)).unwrap();
    }

    /// Windows has no executable bit to check.
    #[cfg(unix)]
    #[test]
    fn refuses_an_app_without_a_runnable_program() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(dir.path(), |b| add_app(b, "0.9.0", &working("0.9.0"), 0o644));
        let app = staged_app(dir.path(), &a, &AtomicBool::new(false)).unwrap();
        assert!(check_app(&app, "0.9.0").is_err());
    }

    /// For the archives of both systems, whichever one this is.
    #[test]
    fn refuses_anything_outside_the_top_folder() {
        for (root, path) in [
            ("Lyra.app", "Other.app/x"),
            ("Lyra.app", "x"),
            ("Lyra.app", "Lyra.app/../x"),
            ("Lyra", "Lyra.app/x"),
            ("Lyra", "Lyra/../x"),
            ("Lyra", "/Lyra/x"),
        ] {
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
            assert!(unpack(&a, &dir.path().join("out"), root, &AtomicBool::new(false)).is_err(), "{path}");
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
        assert!(unpack(&a, &dir.path().join("out"), "Lyra.app", &AtomicBool::new(false)).is_err());
    }
}
