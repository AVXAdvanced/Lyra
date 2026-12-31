//! What exactly this copy of Lyra was built from: the commit, the compiler
//! and the libraries. For About and bug reports only; updates and packages
//! go by the plain version number. Collected by build.rs, along with the
//! switches in flags.toml: `UPDATES`, `AUTO_UPDATES`, `ALLOW_PRERELEASE`,
//! `UNSTABLE` and `DEV_OPTIONS`.

include!(concat!(env!("OUT_DIR"), "/libraries.rs"));
include!(concat!(env!("OUT_DIR"), "/flags.rs"));

/// Short hash of the commit, with `-dirty` if a release build had uncommitted
/// changes, unless `disable_dirty` in flags.toml leaves that out.
/// Empty when built without Git, e.g. from a source archive.
pub const COMMIT: &str = env!("LYRA_COMMIT");
/// The day of that commit, as `2026-12-23`; empty along with it.
pub const COMMIT_DATE: &str = env!("LYRA_COMMIT_DATE");
/// e.g. `1.92.0`
pub const RUSTC: &str = env!("LYRA_RUSTC");
pub const DEVELOPMENT: bool = cfg!(debug_assertions);

/// Libraries worth a line of their own in the version details, which says
/// what each is for (`VersionDetails` in ui/settings.slint).
const MAIN: &[&str] = &["age", "slint", "keyring", "ed25519-dalek", "ureq"];

/// `(name, version)` of the main libraries, in the order they're shown.
pub fn main_libraries() -> impl Iterator<Item = (&'static str, &'static str)> {
    MAIN.iter().filter_map(|name| LIBRARIES.iter().find(|(n, _)| n == name).copied())
}

/// The remaining ones in a single line: `arboard 3.7.0, chrono 0.4.45, …`
pub fn other_libraries() -> String {
    list(LIBRARIES.iter().filter(|(name, _)| !MAIN.contains(name)))
}

/// e.g. `macOS (aarch64)`
pub fn system() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    };
    format!("{os} ({})", std::env::consts::ARCH)
}

/// Everything as text to paste into a bug report. Always in English, and
/// holds nothing about the user or their files.
pub fn report() -> String {
    let commit = if COMMIT.is_empty() { "unknown".into() } else { format!("{COMMIT} ({COMMIT_DATE})") };
    format!(
        "Lyra {}\nCommit: {commit}\nBuild: {}\nSystem: {}\nRust: {RUSTC}\nLibraries: {}\n",
        env!("CARGO_PKG_VERSION"),
        if DEVELOPMENT { "development" } else { "release" },
        system(),
        list(LIBRARIES.iter()),
    )
}

fn list<'a>(libraries: impl Iterator<Item = &'a (&'a str, &'a str)>) -> String {
    libraries.map(|(name, version)| format!("{name} {version}")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_libraries() {
        // a renamed or removed dependency must be updated in MAIN, too
        assert_eq!(main_libraries().count(), MAIN.len());
        for (name, version) in LIBRARIES {
            assert!(version.starts_with(|c: char| c.is_ascii_digit()), "{name}: {version:?}");
        }
        assert!(!other_libraries().contains("ed25519-dalek"));
    }

    #[test]
    fn report_names_the_version() {
        let report = report();
        assert!(report.starts_with(concat!("Lyra ", env!("CARGO_PKG_VERSION"), "\n")));
        assert!(report.contains("age ") && report.contains(&system()));
        assert_eq!(COMMIT.is_empty(), COMMIT_DATE.is_empty());
    }
}
