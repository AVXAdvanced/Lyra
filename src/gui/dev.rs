//! Development options: running the roundtrip tests from inside the app.
//!
//! The running instance starts a copy of itself with [`ROUNDTRIP_ARG`] and
//! quits. That copy runs `cargo test --test roundtrip` before opening its
//! window, then shows the result.
//!
//! Debug builds only. Release builds get the stubs at the end, which never
//! run anything, so a shipped Lyra can't be made to start cargo (with
//! `--dev-roundtrip`) and doesn't carry the path of the checkout it was
//! built from.

#[cfg(debug_assertions)]
pub use debug::*;
#[cfg(not(debug_assertions))]
pub use release::*;

/// What the relaunched instance shows once it's open.
pub struct RoundtripResult {
    pub passed: bool,
    pub summary: String,
}

#[cfg(debug_assertions)]
mod debug {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::RoundtripResult;
    use crate::gui::i18n::tr;

    /// Passed to the relaunched instance so it runs the tests before starting.
    pub const ROUNDTRIP_ARG: &str = "--dev-roundtrip";

    /// The source checkout this binary was built from.
    fn manifest_dir() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }

    /// The tests need the source tree and cargo, so only builds run from a
    /// checkout can use them.
    pub fn roundtrip_available() -> bool {
        manifest_dir().join("tests").join("roundtrip.rs").exists()
    }

    /// In the user's own cache folder. A fixed name in a shared temp folder
    /// (`/tmp` on Linux) could be a symlink planted by another user, and writing
    /// the log would then overwrite whatever it points to.
    fn log_path() -> PathBuf {
        let dir = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("lyra");
        let _ = fs::create_dir_all(&dir);
        dir.join("roundtrip.log")
    }

    /// Starts the relaunching copy. The caller quits the event loop afterwards.
    pub fn relaunch_for_roundtrip() -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let mut cmd = Command::new(exe);
        cmd.arg(ROUNDTRIP_ARG)
            // The parent's terminal or IDE run window goes away when it quits;
            // writing to it then would fail.
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Leave the parent's process group, or whatever launched Lyra (an IDE run
        // configuration, `cargo run` in a terminal) kills this copy along with it.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        }
        cmd.spawn()?;
        Ok(())
    }

    /// Whether this instance was started to run the tests.
    pub fn requested() -> bool {
        std::env::args().skip(1).any(|a| a == ROUNDTRIP_ARG)
    }

    /// Runs the roundtrip tests and saves the full output to a log file.
    pub fn run_roundtrip() -> RoundtripResult {
        // `cargo run` sets CARGO; otherwise rely on PATH.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let log = log_path();
        let output = Command::new(cargo)
            .args(["test", "--test", "roundtrip"])
            .current_dir(manifest_dir())
            .output();

        let output = match output {
            Ok(o) => o,
            Err(e) => {
                return RoundtripResult { passed: false, summary: tr!("cargo could not be started: {}", e) };
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let _ = fs::write(&log, format!("{stdout}\n{stderr}"));

        let result_line = stdout
            .lines()
            .rev()
            .find(|l| l.starts_with("test result:"))
            .map(str::to_owned)
            // a build failure never gets as far as a result line
            .or_else(|| stderr.lines().find(|l| l.starts_with("error")).map(str::to_owned))
            .unwrap_or_else(|| tr!("No test results were reported."));

        RoundtripResult {
            passed: output.status.success(),
            summary: tr!("{0}\n\nFull output: {1}", result_line, log.display()),
        }
    }
}

#[cfg(not(debug_assertions))]
mod release {
    use super::RoundtripResult;

    pub fn roundtrip_available() -> bool {
        false
    }

    pub fn requested() -> bool {
        false
    }

    pub fn run_roundtrip() -> RoundtripResult {
        RoundtripResult { passed: false, summary: String::new() }
    }

    pub fn relaunch_for_roundtrip() -> std::io::Result<()> {
        Err(std::io::Error::other("the roundtrip tests are only in debug builds"))
    }
}
