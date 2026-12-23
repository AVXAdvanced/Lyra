//! Names for packages and folders, and how paths are shown.

use super::*;

/// `.lyra` files are decrypted; everything else is encrypted.
pub(super) fn is_package(path: &Path, is_dir: bool) -> bool {
    !is_dir && path.extension().is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION))
}

pub(super) fn describe_counts(paths: &[PathBuf]) -> String {
    let dirs = paths.iter().filter(|p| p.is_dir()).count();
    match (paths.len() - dirs, dirs) {
        (f, 0) => trn!("{n} file", "{n} files", f),
        (0, d) => trn!("{n} folder", "{n} folders", d),
        (f, d) => trc!(
            "files and folders",
            "{0} and {1}",
            trn!("{n} file", "{n} files", f),
            trn!("{n} folder", "{n} folders", d)
        ),
    }
}

pub(super) fn default_package_name(entries: &[&Entry]) -> String {
    let name = match entries {
        [one] if one.is_dir => file_name(&one.path),
        [one] => one.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        many => {
            let parent = parent_of(&many[0].path);
            let shared = many.iter().all(|e| parent_of(&e.path) == parent);
            parent.file_name().filter(|_| shared).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        }
    };
    // a package's own name can't start with a dot, as in ".env"
    let name = name.trim_start_matches('.');
    if name.is_empty() { tr!("package") } else { name.to_string() }
}

/// A folder for a narrow column. A long path keeps its end, which is the part
/// that tells folders apart.
pub(super) fn short_path(path: &Path) -> String {
    const LONGEST: usize = 24;
    let full = display_path(path);
    if full.chars().count() <= LONGEST {
        return full;
    }
    let parts: Vec<String> = path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let end = |n: usize| format!("…/{}", parts[parts.len().saturating_sub(n)..].join("/"));
    if end(2).chars().count() <= LONGEST { end(2) } else { end(1) }
}

/// Why a package name can't be used, if it can't.
pub(super) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(tr!("Enter a package name."));
    }
    if name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(tr!("Names cannot contain slashes or start with a period."));
    }
    Ok(())
}

/// A name for a new package in `dir`, without `.lyra`. A file or folder that's
/// only called `name` isn't in the way: usually it's what is being packed.
pub(super) fn free_package_name(dir: &Path, name: &str, taken: &[String]) -> String {
    free_name(name, taken, |n| dir.join(format!("{n}.{EXTENSION}")).exists())
}

/// A name for a new folder in `dir` to extract into. The package itself, which
/// is usually beside it, isn't in the way.
pub(super) fn free_folder_name(dir: &Path, name: &str, taken: &[String]) -> String {
    free_name(name, taken, |n| dir.join(n).exists())
}

/// `name`, or `name 2`, `name 3`... whichever doesn't exist yet and wasn't
/// already chosen in `taken`. Capitals don't tell names apart there: most
/// disks on macOS and Windows don't.
fn free_name(name: &str, taken: &[String], exists: impl Fn(&str) -> bool) -> String {
    let free = |n: &str| !taken.iter().any(|t| t.to_lowercase() == n.to_lowercase()) && !exists(n);
    if free(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| free(n)).expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::home::tests::file;

    #[test]
    fn packages_are_named_after_their_files() {
        let (a, b, c) = (file("/x/trip/a.txt"), file("/x/trip/b.txt"), file("/x/c.txt"));
        assert_eq!(default_package_name(&[&a]), "a");
        assert_eq!(default_package_name(&[&a, &b]), "trip");
        assert_eq!(default_package_name(&[&a, &c]), "package");
    }

    #[test]
    fn a_suggested_name_is_always_usable() {
        for path in ["/x/.env", "/x/...", "/x/.config.toml"] {
            assert_eq!(check_name(&default_package_name(&[&file(path)])), Ok(()), "{path}");
        }
    }

    #[test]
    fn separate_packages_never_share_a_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("notes.lyra"), b"").unwrap();
        let mut taken = Vec::new();
        // differing only in capitals, on disks that tell those apart too
        for name in ["notes", "report", "Report"] {
            taken.push(free_package_name(dir.path(), name, &taken));
        }
        assert_eq!(taken, ["notes 2", "report", "Report 2"]);
    }

    /// Packing `photos/` beside itself, then opening `photos.lyra` elsewhere
    /// or after the folder is gone, gives `photos` both times.
    #[test]
    fn what_is_packed_or_opened_does_not_take_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, package) = (dir.path().join("photos"), dir.path().join("photos.lyra"));
        fs::create_dir(&folder).unwrap();
        assert_eq!(free_package_name(dir.path(), "photos", &[]), "photos");
        assert_eq!(free_folder_name(dir.path(), "photos", &[]), "photos 2");

        fs::remove_dir(&folder).unwrap();
        fs::write(&package, b"").unwrap();
        assert_eq!(free_folder_name(dir.path(), "photos", &[]), "photos");
        assert_eq!(free_package_name(dir.path(), "photos", &[]), "photos 2");
    }

    #[test]
    fn long_folders_keep_their_end() {
        assert_eq!(short_path(Path::new("/x/photos")), "/x/photos");
        assert_eq!(short_path(Path::new("/volumes/backup drive/work/2026/taxes")), "…/2026/taxes");
        assert_eq!(short_path(Path::new("/volumes/a rather long folder/another long one")), "…/another long one");
    }

    #[test]
    fn only_lyra_files_are_packages() {
        assert!(is_package(Path::new("/x/a.lyra"), false));
        assert!(is_package(Path::new("/x/a.LYRA"), false));
        assert!(!is_package(Path::new("/x/a.lyra"), true));
        assert!(!is_package(Path::new("/x/a.txt"), false));
    }
}
