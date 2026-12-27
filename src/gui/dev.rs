//! Development options: running the roundtrip tests from inside the app.
//!
//! The running instance starts a copy of itself with [`ROUNDTRIP_ARG`] and
//! quits. That copy runs `cargo test --test roundtrip` before opening its
//! window, then shows the result.
//!
//! Only with `dev_options = true` in flags.toml, in debug and release builds
//! alike. Without it there are just the stubs at the end, which never run
//! anything, so such a Lyra can't be made to start cargo (with
//! `--dev-roundtrip`).

#[cfg(dev_options)]
pub use enabled::*;
#[cfg(not(dev_options))]
pub use disabled::*;

/// What the relaunched instance shows once it's open.
pub struct RoundtripResult {
    pub passed: bool,
    pub summary: String,
}

#[cfg(dev_options)]
mod enabled {
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use super::RoundtripResult;
    use crate::gui::i18n::tr;

    /// Passed to the relaunched instance so it runs the tests before starting.
    pub const ROUNDTRIP_ARG: &str = "--dev-roundtrip";

    /// The source checkout this Lyra was built in and still runs from: the
    /// folder with the `target` folder it's in. Found that way rather than
    /// compiled in, because the path often has the user's name in it.
    fn checkout() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let target = exe.ancestors().find(|dir| dir.file_name().is_some_and(|name| name == "target"))?;
        let root = target.parent()?;
        let complete = root.join("Cargo.toml").is_file() && root.join("tests").join("roundtrip.rs").is_file();
        complete.then(|| root.to_path_buf())
    }

    /// The tests need the source tree and cargo, so only builds run from a
    /// checkout can use them.
    pub fn roundtrip_available() -> bool {
        checkout().is_some()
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
        let Some(checkout) = checkout() else {
            return RoundtripResult { passed: false, summary: tr!("Requires the source code from which Lyra was built.") };
        };
        // `cargo run` sets CARGO; otherwise rely on PATH.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let log = log_path();
        let output = Command::new(cargo)
            .args(["test", "--test", "roundtrip"])
            .current_dir(checkout)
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

#[cfg(not(dev_options))]
mod disabled {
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
        Err(std::io::Error::other("this Lyra was built without development options"))
    }
}
