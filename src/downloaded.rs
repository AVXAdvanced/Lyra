//! Carries a package's "downloaded from the internet" mark over to what's
//! extracted from it.
//!
//! Systems mark files that arrive from the internet and check marked programs
//! before they first run (Gatekeeper on macOS, SmartScreen and Office on
//! Windows). Files Lyra writes are new, so without this a program inside a
//! downloaded package would skip that check.
//!
//! The permissions inside a package are chosen by whoever made it, and
//! read-only files can't be marked. So everything is made writable for the
//! moment it takes to mark it, and whatever still can't be marked is reported.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Gives everything in `extracted` the mark `package` has, if it has one.
/// Returns what couldn't be marked, relative to `extracted`.
pub(crate) fn propagate(package: &Path, extracted: &Path) -> Vec<PathBuf> {
    let Some(mark) = system::read(package) else { return Vec::new() };
    let mut failed = Vec::new();
    mark_tree(extracted, &|path| put(path, &mark), &mut failed);
    failed.iter().map(|p| p.strip_prefix(extracted).unwrap_or(p).to_path_buf()).collect()
}

fn put(path: &Path, mark: &system::Mark) -> io::Result<()> {
    #[cfg(test)]
    if REFUSE.with_borrow(|name| name.is_some_and(|n| path.ends_with(n))) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    system::put(path, mark)
}

#[cfg(test)]
thread_local! {
    /// Tests: pretend the file with this name can't be marked.
    pub(crate) static REFUSE: std::cell::RefCell<Option<&'static str>> = const { std::cell::RefCell::new(None) };
}

fn mark_tree(path: &Path, put: &dyn Fn(&Path) -> io::Result<()>, failed: &mut Vec<PathBuf>) {
    let Ok(meta) = fs::symlink_metadata(path) else { return failed.push(path.to_path_buf()) };
    let original = make_writable(path, &meta);
    let mut ok = (meta.is_dir() && !system::MARKS_FOLDERS) || put(path).is_ok();
    if meta.is_dir() {
        // read to the end first, so deep trees don't keep many folders open
        match fs::read_dir(path).and_then(|entries| entries.collect::<io::Result<Vec<_>>>()) {
            Ok(entries) => entries.iter().for_each(|e| mark_tree(&e.path(), put, failed)),
            Err(_) => ok = false,
        }
    }
    if !ok {
        failed.push(path.to_path_buf());
    }
    if let Some(original) = original {
        let _ = fs::set_permissions(path, original);
    }
}

/// Deletes a folder of extracted files, including read-only ones.
pub(crate) fn delete_tree(dir: &Path) -> io::Result<()> {
    fn unlock(path: &Path) {
        let Ok(meta) = fs::symlink_metadata(path) else { return };
        make_writable(path, &meta);
        if meta.is_dir() {
            let entries: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().collect();
            entries.iter().for_each(|e| unlock(&e.path()));
        }
    }
    unlock(dir);
    fs::remove_dir_all(dir)
}

/// Lets the owner change `path` (and list it, if it's a folder). Returns the
/// permissions to put back, if they had to change.
fn make_writable(path: &Path, meta: &fs::Metadata) -> Option<fs::Permissions> {
    // Packages only contain files and folders; never follow anything else.
    if !meta.is_dir() && !meta.is_file() {
        return None;
    }
    let original = meta.permissions();
    let mut writable = original.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        writable.set_mode(original.mode() | if meta.is_dir() { 0o700 } else { 0o600 });
    }
    #[cfg(not(unix))]
    writable.set_readonly(false);
    if writable == original {
        return None;
    }
    fs::set_permissions(path, writable).ok()?;
    Some(original)
}

/// The quarantine attribute. Like Archive Utility, folders get it too: apps
/// are folders.
#[cfg(target_os = "macos")]
mod system {
    use std::io;
    use std::path::Path;

    pub(super) const MARKS_FOLDERS: bool = true;
    pub(super) const ATTR: &str = "com.apple.quarantine";
    pub(super) type Mark = Vec<u8>;

    pub(super) fn read(package: &Path) -> Option<Mark> {
        xattr::get_deref(package, ATTR).ok().flatten()
    }

    pub(super) fn put(path: &Path, mark: &Mark) -> io::Result<()> {
        xattr::set(path, ATTR, mark)
    }
}

/// Linux has no system-wide check, but browsers note where a file came from in
/// these attributes (freedesktop.org's common extended attributes), and other
/// programs can look at them.
#[cfg(target_os = "linux")]
mod system {
    use std::io;
    use std::path::Path;

    pub(super) const MARKS_FOLDERS: bool = false;
    const ATTRS: [&str; 2] = ["user.xdg.origin.url", "user.xdg.referrer.url"];
    pub(super) type Mark = Vec<(&'static str, Vec<u8>)>;

    pub(super) fn read(package: &Path) -> Option<Mark> {
        let mark: Mark =
            ATTRS.iter().filter_map(|a| Some((*a, xattr::get_deref(package, a).ok().flatten()?))).collect();
        (!mark.is_empty()).then_some(mark)
    }

    pub(super) fn put(path: &Path, mark: &Mark) -> io::Result<()> {
        mark.iter().try_for_each(|(attr, value)| xattr::set(path, attr, value))
    }
}

/// The Mark of the Web: a `Zone.Identifier` stream on the file. Like Explorer
/// and 7-Zip, only files get it.
#[cfg(windows)]
mod system {
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    pub(super) const MARKS_FOLDERS: bool = false;
    pub(super) type Mark = Vec<u8>;

    /// The mark is a few lines of text, though it can hold long addresses.
    const MAX_LEN: u64 = 64 * 1024;
    /// Just "from the internet", for a mark that's too long to copy.
    const PLAIN: &[u8] = b"[ZoneTransfer]\r\nZoneId=3\r\n";

    fn stream(path: &Path) -> PathBuf {
        let mut name = OsString::from(path.as_os_str());
        name.push(":Zone.Identifier");
        PathBuf::from(name)
    }

    pub(super) fn read(package: &Path) -> Option<Mark> {
        let source = stream(package);
        let len = fs::metadata(&source).ok()?.len();
        Some(if len > MAX_LEN { PLAIN.to_vec() } else { fs::read(&source).unwrap_or_else(|_| PLAIN.to_vec()) })
    }

    pub(super) fn put(path: &Path, mark: &Mark) -> io::Result<()> {
        fs::write(stream(path), mark)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod system {
    use std::io;
    use std::path::Path;

    pub(super) const MARKS_FOLDERS: bool = false;
    pub(super) type Mark = ();

    pub(super) fn read(_: &Path) -> Option<Mark> {
        None
    }

    pub(super) fn put(_: &Path, _: &Mark) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux", windows)))]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use age::secrecy::SecretString;

    use super::REFUSE;
    use crate::{EncryptOptions, LyraError, Unlock, decrypt_package, decrypt_package_asking, encrypt_paths};

    #[cfg(target_os = "macos")]
    const MARK: &[u8] = b"0081;6750a2b3;Safari;";
    #[cfg(target_os = "linux")]
    const MARK: &[u8] = b"https://example.com/stuff.lyra";
    #[cfg(windows)]
    const MARK: &[u8] = b"[ZoneTransfer]\r\nZoneId=3\r\n";

    #[cfg(target_os = "macos")]
    const ATTR: &str = "com.apple.quarantine";
    #[cfg(target_os = "linux")]
    const ATTR: &str = "user.xdg.origin.url";

    #[cfg(unix)]
    fn mark_of(path: &Path) -> Option<Vec<u8>> {
        xattr::get(path, ATTR).unwrap()
    }
    #[cfg(windows)]
    fn mark_of(path: &Path) -> Option<Vec<u8>> {
        fs::read(format!("{}:Zone.Identifier", path.display())).ok()
    }

    #[cfg(unix)]
    fn set_mark(path: &Path) {
        xattr::set(path, ATTR, MARK).unwrap();
    }
    #[cfg(windows)]
    fn set_mark(path: &Path) {
        fs::write(format!("{}:Zone.Identifier", path.display()), MARK).unwrap();
    }

    fn password() -> SecretString {
        SecretString::from("pw".to_string())
    }

    fn set_readonly(path: &Path, readonly: bool) {
        let mut p = fs::metadata(path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(readonly);
        fs::set_permissions(path, p).unwrap();
    }

    /// Packs a folder with a normal and a read-only file; returns (package,
    /// folder to extract into).
    fn package(dir: &Path, downloaded: bool) -> (PathBuf, PathBuf) {
        let src = dir.join("stuff");
        fs::create_dir_all(src.join("inner")).unwrap();
        fs::write(src.join("inner").join("run"), b"#!/bin/sh\n").unwrap();
        fs::write(src.join("inner").join("locked"), b"#!/bin/sh\n").unwrap();
        set_readonly(&src.join("inner").join("locked"), true);
        let package = dir.join("stuff.lyra");
        let options = EncryptOptions { scrypt_work_factor: Some(2), ..Default::default() };
        encrypt_paths(&[src], &package, password(), &options, &mut |_, _| {}).unwrap();
        if downloaded {
            set_mark(&package);
        }
        (package, dir.join("out"))
    }

    /// Lyra's hidden staging folders in `dir`.
    fn leftovers(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".lyra-")).count()
    }

    #[test]
    fn a_downloaded_package_marks_what_it_extracts() {
        let dir = tempfile::tempdir().unwrap();
        let (package, out) = package(dir.path(), true);
        let report = decrypt_package(&package, &out, password(), &mut |_, _| {}).unwrap();
        assert!(report.unmarked.is_empty(), "{:?}", report.unmarked);
        let inner = out.join("stuff").join("inner");
        assert_eq!(mark_of(&inner.join("run")).as_deref(), Some(MARK));
        assert_eq!(mark_of(&inner.join("locked")).as_deref(), Some(MARK));
        if super::system::MARKS_FOLDERS {
            for folder in [&out, &out.join("stuff"), &inner] {
                assert_eq!(mark_of(folder).as_deref(), Some(MARK), "{}", folder.display());
            }
        }
        // marked, and still read-only
        assert!(fs::metadata(inner.join("locked")).unwrap().permissions().readonly());
        assert!(!fs::metadata(inner.join("run")).unwrap().permissions().readonly());
    }

    #[test]
    fn a_local_package_adds_no_mark() {
        let dir = tempfile::tempdir().unwrap();
        let (package, out) = package(dir.path(), false);
        let mut ask = |_: &[PathBuf]| panic!("nothing to ask about");
        decrypt_package_asking(&package, &out, Unlock::Password(password()), &mut |_, _| {}, &mut ask).unwrap();
        assert_eq!(mark_of(&out.join("stuff").join("inner").join("run")), None);
    }

    /// Whoever makes a package can give folders any permissions, too.
    #[cfg(unix)]
    #[test]
    fn permissions_cant_hide_files_from_marking() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (package, _) = package(dir.path(), true);
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("folder")).unwrap();
        let modes = [0o000, 0o111, 0o444, 0o555, 0o755];
        for mode in modes {
            let file = tree.join("folder").join(format!("{mode:o}"));
            fs::write(&file, b"x").unwrap();
            fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        }
        for folder_mode in [0o000, 0o111, 0o311, 0o555] {
            fs::set_permissions(tree.join("folder"), PermissionsExt::from_mode(folder_mode)).unwrap();
            assert_eq!(super::propagate(&package, &tree), Vec::<PathBuf>::new());
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&tree.join("folder")), folder_mode);
            fs::set_permissions(tree.join("folder"), PermissionsExt::from_mode(0o755)).unwrap();
            for m in modes {
                let file = tree.join("folder").join(format!("{m:o}"));
                assert_eq!(mode(&file), m);
                fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap();
                assert_eq!(mark_of(&file).as_deref(), Some(MARK), "{m:o} in {folder_mode:o}");
                xattr::remove(&file, ATTR).unwrap();
                fs::set_permissions(&file, PermissionsExt::from_mode(m)).unwrap();
            }
        }
        // and none of it stops the folder from being deleted
        fs::set_permissions(tree.join("folder"), PermissionsExt::from_mode(0o555)).unwrap();
        super::delete_tree(&tree).unwrap();
        assert!(!tree.exists());
    }

    #[test]
    fn asks_before_keeping_unmarked_files() {
        let dir = tempfile::tempdir().unwrap();
        let (package, out) = package(dir.path(), true);
        REFUSE.set(Some("locked"));
        let locked = Path::new("stuff").join("inner").join("locked");

        let open = |keep: bool| {
            let mut asked = Vec::new();
            let mut ask = |files: &[PathBuf]| {
                // nothing is in place until it's answered
                assert!(!out.exists());
                asked = files.to_vec();
                keep
            };
            let r = decrypt_package_asking(&package, &out, Unlock::Password(password()), &mut |_, _| {}, &mut ask);
            assert_eq!(asked, std::slice::from_ref(&locked));
            r
        };
        assert!(matches!(open(false), Err(LyraError::Declined)));
        assert!(!out.exists() && package.exists());
        assert_eq!(leftovers(dir.path()), 0);

        assert_eq!(open(true).unwrap().unmarked, std::slice::from_ref(&locked));
        assert!(out.join(&locked).exists());
        REFUSE.set(None);
    }
}
