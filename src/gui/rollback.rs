//! Making sure an update works before the version it replaced is deleted,
//! and going back to that version if it doesn't.
//!
//! A Lyra that can't start can't offer a way back either, so the previous
//! version does the watching. After `install` has put the new version in
//! place, the staging folder next to it still holds the old one:
//!
//! 1. Lyra starts the *old* copy, in the staging folder, with [`WATCH_ARG`],
//!    and quits. That copy opens the new version once Lyra is gone.
//! 2. The new version writes [`OK_FILE`] into the staging folder when its
//!    window has been up for [`SETTLE`], or when it's quit normally before
//!    that. The old copy sees it and exits; the new one deletes the folder.
//! 3. If the new version ends without having written it, the old copy asks
//!    whether to go back. That's two renames, after which the old version is
//!    where it was. It remembers the version that failed, and warns
//!    before installing it again.
//! 4. If the new version does neither for [`PATIENCE`], it may be frozen, or
//!    just slow: the old copy asks whether to go back or to keep waiting.
//!
//! The question can be closed, or cut off by a shutdown, with the new version
//! still in place and nobody watching. So a new version that hasn't been
//! confirmed and isn't being watched starts the old copy again, as in 1.
//! It's being watched if it was started with [`WATCHED_ARG`] or
//! [`WATCHING_FILE`] is locked. Watchers do both since [`WATCHES_AGAIN`].
//!
//! Nothing is ever undone without asking, and only the version that was
//! just replaced can come back: this is no way to install an older one.
//!
//! Every version has to keep to this, since it's always the *previous* one
//! that watches: the names of the files below, the fields of [`Pending`],
//! [`SELF_TEST_ARG`], [`WATCHED_ARG`], the lock on [`WATCHING_FILE`] and
//! writing [`OK_FILE`] can't change. And anything the
//! old version couldn't cope with, such as moving the history or the keys to
//! a new format, has to wait until [`is_settled`], when there's no going
//! back anymore.

use std::cell::{Cell, RefCell};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use slint::{CloseRequestResponse, ComponentHandle};
use slint::winit_030::{WinitWindowAccessor, winit::window::UserAttentionType};

use super::i18n::{self, tr};
use super::install::{self, STAGING_PREFIX};
use super::settings::Settings;
use super::{Flags, RecoveryWindow, Theme, build_info, font, motion, owner, updates};

/// Starts Lyra as the watcher described above, instead of its window.
const WATCH_ARG: &str = "--watch-update";
/// Tells the new version that the watcher started it. Lyra otherwise ignores it.
const WATCHED_ARG: &str = "--watched";
/// The first version whose watcher passes [`WATCHED_ARG`] and holds the lock.
const WATCHES_AGAIN: &str = "0.13.0";
/// Makes Lyra print its name and version and quit. `install` runs a download
/// with it before putting it in place: one that can't even do that (a
/// missing system library, the wrong processor) never replaces anything.
pub const SELF_TEST_ARG: &str = "--self-test";

/// The previous version, inside the staging folder.
#[cfg(target_os = "macos")]
pub const OLD: &str = "old.app";
#[cfg(target_os = "windows")]
pub const OLD: &str = "old.exe";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const OLD: &str = "old";
/// The new version, after going back.
#[cfg(target_os = "macos")]
const FAILED: &str = "failed.app";
#[cfg(target_os = "windows")]
const FAILED: &str = "failed.exe";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const FAILED: &str = "failed";

const PENDING_FILE: &str = "update.json";
const OK_FILE: &str = "ok";
/// Locked by the watcher for as long as it runs.
const WATCHING_FILE: &str = "watching";
/// Written after going back: what's left of the folder can go.
const UNDONE_FILE: &str = "undone";

/// How long the new version has to run before it counts as working.
const SETTLE: Duration = Duration::from_secs(10);
/// From then until it deletes the old one: the watcher, which runs from it,
/// needs a moment to notice and exit (Windows can't delete a running program).
const DELETE_AFTER: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(200);
/// How long the new version may take before the watcher asks about it. One
/// that works is heard from after [`SETTLE`] and however long it takes to open.
const PATIENCE: Duration = Duration::from_secs(30);
/// The same after "Keep waiting".
const MORE_PATIENCE: Duration = Duration::from_secs(60);
/// How long a watcher may take to lock [`WATCHING_FILE`].
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the watcher waits for the old Lyra to quit.
const QUIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Leftover staging folders older than this are removed at startup. Newer
/// ones may belong to another Lyra that's updating right now.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// What the staging folder says about its update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub from: String,
    pub to: String,
    /// The file name of the installed app, next to the staging folder.
    pub app: String,
}

impl Pending {
    pub fn save(&self, staging: &Path) -> io::Result<()> {
        let file = File::create(staging.join(PENDING_FILE))?;
        serde_json::to_writer(&file, self)?;
        file.sync_all()
    }

    fn load(staging: &Path) -> Option<Self> {
        let pending: Self = serde_json::from_slice(&fs::read(staging.join(PENDING_FILE)).ok()?).ok()?;
        // a plain name, so it can't lead out of the folder
        let mut parts = Path::new(&pending.app).components();
        let plain = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
        plain.then_some(pending)
    }
}

/// Handles the arguments above. True if that was all there was to do.
pub fn handle_args() -> Result<bool, slint::PlatformError> {
    match std::env::args_os().nth(1) {
        Some(arg) if arg == SELF_TEST_ARG => {
            println!("{}", self_test_answer(env!("CARGO_PKG_VERSION")));
            Ok(true)
        }
        Some(arg) if arg == WATCH_ARG => watch().map(|()| true),
        _ => Ok(false),
    }
}

/// What version `version` prints for [`SELF_TEST_ARG`].
pub fn self_test_answer(version: &str) -> String {
    format!("lyra {version}")
}

// ---- in the new version ----

/// How this run of Lyra is going, for [`confirm`] and the exit hook.
static STATE: AtomicU8 = AtomicU8::new(STARTING);
const STARTING: u8 = 0;
const RUNNING: u8 = 1;
const SETTLED: u8 = 2;
const FAILED_RUN: u8 = 3;

/// The staging folder of the update that installed this Lyra, if it hasn't
/// been confirmed yet.
static UPDATE: OnceLock<PathBuf> = OnceLock::new();

/// Whether this version is here to stay. While it isn't, the previous one
/// may still come back, and has to find everything as it left it.
#[allow(dead_code)] // for the next change of a file format; see the top
pub fn is_settled() -> bool {
    UPDATE.get().is_none() || STATE.load(Ordering::Relaxed) == SETTLED
}

/// One run of Lyra's window, from before it's made until it's closed. If the
/// run fails in between, the update it may be the first run of isn't confirmed.
pub struct Run(());

impl Run {
    /// Also removes what earlier updates left behind. `None` if a watcher is
    /// about to open Lyra instead, and this process should quit.
    pub fn start() -> Option<Self> {
        if install::supported()
            && let Some(app) = install::installed_app()
        {
            clean_up(&app, env!("CARGO_PKG_VERSION"));
            if let Some(staging) = unconfirmed(&app, env!("CARGO_PKG_VERSION")) {
                let watched = std::env::args_os().skip(1).any(|arg| arg == WATCHED_ARG);
                if needs_watcher(&staging, watched) && watch_again(&staging) {
                    return None;
                }
                let _ = UPDATE.set(staging);
            }
        }
        Some(Self(()))
    }

    /// Call right before the event loop starts.
    pub fn window_ready(&self) {
        if UPDATE.get().is_none() {
            return;
        }
        // the first thing the event loop does
        slint::Timer::single_shot(Duration::ZERO, || {
            STATE.store(RUNNING, Ordering::Relaxed);
            #[cfg(target_os = "macos")]
            confirm_at_exit();
        });
        slint::Timer::single_shot(SETTLE, || {
            confirm();
            slint::Timer::single_shot(DELETE_AFTER, || {
                if let Some(staging) = UPDATE.get() {
                    thread::spawn(move || fs::remove_dir_all(staging));
                }
            });
        });
    }

    /// The window was closed, or failed.
    pub fn finish(self, ok: bool) {
        if ok {
            confirm();
        } else {
            STATE.store(FAILED_RUN, Ordering::Relaxed);
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if thread::panicking() {
            STATE.store(FAILED_RUN, Ordering::Relaxed);
        }
    }
}

/// Whether nobody is watching this version, and its watcher would let it know.
/// `watched` is whether it was started with [`WATCHED_ARG`].
fn needs_watcher(staging: &Path, watched: bool) -> bool {
    !watched
        && Pending::load(staging).is_some_and(|p| !updates::is_newer(WATCHES_AGAIN, &p.from))
        && !is_being_watched(staging)
}

/// Starts the watcher again. False if it doesn't get going: then this version
/// just has to run without one, rather than not at all.
fn watch_again(staging: &Path) -> bool {
    let Ok(mut watcher) = spawn_watcher(staging) else { return false };
    let start = Instant::now();
    while start.elapsed() < LOCK_TIMEOUT * 2 {
        if is_being_watched(staging) {
            return true;
        }
        if !matches!(watcher.try_wait(), Ok(None)) {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = watcher.kill();
    let _ = watcher.wait();
    false
}

fn watching_file(staging: &Path) -> io::Result<File> {
    File::options().write(true).create(true).truncate(false).open(staging.join(WATCHING_FILE))
}

fn is_being_watched(staging: &Path) -> bool {
    watching_file(staging).is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)))
}

/// Tells the watcher that this version works, once its window has been up.
fn confirm() {
    if STATE.compare_exchange(RUNNING, SETTLED, Ordering::Relaxed, Ordering::Relaxed).is_ok()
        && let Some(staging) = UPDATE.get()
    {
        let _ = File::create(staging.join(OK_FILE));
    }
}

/// Quitting from the menu or the Dock on macOS ends the process from inside
/// the event loop, so nothing after it runs. A crash doesn't get here, and
/// after a failure [`confirm`] does nothing.
#[cfg(target_os = "macos")]
fn confirm_at_exit() {
    unsafe extern "C" {
        fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
    }
    extern "C" fn at_exit() {
        confirm();
    }
    // SAFETY: `atexit` is in every C library and takes a function without
    // arguments; this one can't unwind and only creates a file.
    unsafe { atexit(at_exit) };
}

/// Real folders next to `app` (not links to somewhere else) made by updates.
/// What's in them gets run, so in a folder that others can write to, too,
/// theirs are passed over.
fn staging_folders(app: &Path) -> Vec<PathBuf> {
    let Some(entries) = app.parent().and_then(|parent| fs::read_dir(parent).ok()) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(STAGING_PREFIX))
        .map(|e| e.path())
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()))
        .filter(|p| owner::is_trusted(p, app))
        .collect()
}

/// The staging folder of the update that put `app`, at `version`, in place,
/// if it's waiting to hear that it works.
fn unconfirmed(app: &Path, version: &str) -> Option<PathBuf> {
    staging_folders(app).into_iter().find(|staging| {
        !staging.join(OK_FILE).exists()
            && !staging.join(UNDONE_FILE).exists()
            && staging.join(OLD).exists()
            && Pending::load(staging).is_some_and(|p| p.to == version && app.file_name() == Some(p.app.as_ref()))
    })
}

/// Removes staging folders that nothing needs anymore. `app` is the running
/// Lyra, at `version`.
fn clean_up(app: &Path, version: &str) {
    for staging in staging_folders(app) {
        let stale = || {
            let modified = fs::symlink_metadata(&staging).and_then(|m| m.modified()).ok();
            modified.and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age > STALE_AFTER)
        };
        let done = staging.join(OK_FILE).exists() || staging.join(UNDONE_FILE).exists();
        let unneeded = if !staging.join(OLD).exists() {
            // an update that was cancelled, or cut short before the swap
            true
        } else {
            // It holds an app, perhaps the only copy. It's only in the way
            // once this app has been replaced by yet another version.
            Pending::load(&staging).is_some_and(|p| app.file_name() == Some(p.app.as_ref()) && p.to != version && p.from != version)
        };
        if done || (unneeded && stale()) {
            let _ = fs::remove_dir_all(&staging);
        }
    }
}

// ---- in the previous version ----

/// Starts the previous version in `staging` as the watcher. The caller quits
/// right after.
pub fn start_watcher(staging: &Path) -> io::Result<()> {
    spawn_watcher(staging).map(drop)
}

fn spawn_watcher(staging: &Path) -> io::Result<Child> {
    let mut child = detached(Command::new(install::executable(&staging.join(OLD))).arg(WATCH_ARG)).stdin(Stdio::piped()).spawn()?;
    // Never closed: that happens when this process ends, which is how the
    // watcher knows.
    std::mem::forget(child.stdin.take());
    Ok(child)
}

/// Out of reach of whatever ends this process, with no output to lose.
fn detached(command: &mut Command) -> &mut Command {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(command, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
}

/// An update being watched.
#[derive(Debug, Clone)]
struct Watched {
    staging: PathBuf,
    /// Where the new version is, and the old one was.
    app: PathBuf,
    pending: Pending,
}

impl Watched {
    /// The update this process, started from its staging folder, is to watch.
    fn from_this_process() -> Option<Self> {
        Self::from_old(&install::installed_app()?)
    }

    fn from_old(old: &Path) -> Option<Self> {
        let staging = old.parent()?.to_path_buf();
        if old.file_name()? != OLD || !staging.file_name()?.to_str()?.starts_with(STAGING_PREFIX) {
            return None;
        }
        let pending = Pending::load(&staging)?;
        Some(Self { app: staging.parent()?.join(&pending.app), staging, pending })
    }

    fn is_ok(&self) -> bool {
        self.staging.join(OK_FILE).exists()
    }
}

/// Locks [`WATCHING_FILE`] for this process. `None` if another watcher has it;
/// one that's just quitting gets a moment to let go.
fn lock(staging: &Path, timeout: Duration) -> Option<File> {
    let file = watching_file(staging).ok()?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Err(TryLockError::WouldBlock) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => return None,
            // a disk that can't lock files: watch all the same
            Ok(()) | Err(TryLockError::Error(_)) => return Some(file),
        }
    }
}

/// Runs the watcher.
fn watch() -> Result<(), slint::PlatformError> {
    let Some(update) = Watched::from_this_process() else {
        eprintln!("lyra: there is no update to watch");
        return Ok(());
    };
    let Some(lock) = lock(&update.staging, LOCK_TIMEOUT) else {
        eprintln!("lyra: this update is already being watched");
        return Ok(());
    };
    wait_for_end(io::stdin(), QUIT_TIMEOUT);
    let mut trial = Trial::new(launch(&update.app, true), update);
    match trial.wait(PATIENCE) {
        Status::Works => Ok(()),
        status => ask(trial, status, lock),
    }
}

/// Waits until the other end of `pipe` is gone.
fn wait_for_end(mut pipe: impl Read + Send + 'static, timeout: Duration) {
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let _ = io::copy(&mut pipe, &mut io::sink());
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(timeout);
}

/// Starts Lyra at `app`, in a process that ends when it does. `watched` tells
/// it that this is the watcher.
fn launch(app: &Path, watched: bool) -> io::Result<Child> {
    #[cfg(target_os = "macos")]
    {
        // Through the system, so it's an app of its own. A new one (-n) even
        // though this process, too, is "Lyra"; -W waits for it.
        let mut open = Command::new("/usr/bin/open");
        open.args(["-n", "-W"]).arg(app);
        if watched {
            open.args(["--args", WATCHED_ARG]);
        }
        detached(&mut open).spawn()
    }
    #[cfg(not(target_os = "macos"))]
    detached(Command::new(app).args(watched.then_some(WATCHED_ARG))).spawn()
}

/// How the new version is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Not heard from yet: starting, waiting for an answer about the
    /// keychain, or frozen. There's no telling which.
    Silent,
    /// It reported that it works.
    Works,
    /// It ended without having done so.
    Ended,
}

/// The new version, while it has yet to show that it works.
struct Trial {
    update: Watched,
    /// The app, or on macOS the `open` that waits for it. `None` once ended.
    child: Option<Child>,
}

impl Trial {
    fn new(launched: io::Result<Child>, update: Watched) -> Self {
        Self { update, child: launched.ok() }
    }

    fn status(&mut self) -> Status {
        if self.update.is_ok() {
            // `open` has nothing left to wait for; ending it leaves the app
            // alone. Elsewhere the child is the app itself.
            #[cfg(target_os = "macos")]
            self.end_child();
            return Status::Works;
        }
        let Some(child) = &mut self.child else { return Status::Ended };
        if matches!(child.try_wait(), Ok(None)) || is_running(&self.update.app) {
            return Status::Silent;
        }
        self.child = None;
        // it may have written it just before
        if self.update.is_ok() { Status::Works } else { Status::Ended }
    }

    /// Waits until it's clear how it went, for `patience` at most.
    fn wait(&mut self, patience: Duration) -> Status {
        let start = Instant::now();
        loop {
            let status = self.status();
            if status != Status::Silent || start.elapsed() >= patience {
                return status;
            }
            thread::sleep(POLL);
        }
    }

    fn end_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Ends the new version, whatever it's doing.
    fn force_quit(&mut self) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        for signal in ["-TERM", "-KILL"] {
            let running = processes(&self.update.app);
            if running.is_empty() {
                break;
            }
            let _ = Command::new("/bin/kill").arg(signal).args(&running).stderr(Stdio::null()).status();
            let start = Instant::now();
            while is_running(&self.update.app) && start.elapsed() < Duration::from_secs(2) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        if cfg!(target_os = "macos") && is_running(&self.update.app) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.end_child();
        Ok(())
    }
}

/// Whether `app` runs, going by the system's list of processes. `open` can
/// give up on waiting before the app has ended.
#[cfg(target_os = "macos")]
fn is_running(app: &Path) -> bool {
    !processes(app).is_empty()
}

#[cfg(not(target_os = "macos"))]
fn is_running(_app: &Path) -> bool {
    false
}

/// The process IDs of `app`. None if there's no telling: then `open` has to
/// be right.
#[cfg(target_os = "macos")]
fn processes(app: &Path) -> Vec<String> {
    let program = install::executable(app);
    let Ok(list) = Command::new("/bin/ps").args(["-axww", "-o", "pid=,comm="]).stdin(Stdio::null()).output() else { return Vec::new() };
    String::from_utf8_lossy(&list.stdout)
        .lines()
        .filter_map(|line| line.trim().split_once(' '))
        .filter(|(_, path)| Path::new(path.trim()) == program)
        .map(|(pid, _)| pid.to_string())
        .collect()
}

/// Puts the previous version back in its place.
fn undo(update: &Watched) -> io::Result<()> {
    let old = update.staging.join(OLD);
    let failed = update.staging.join(FAILED);
    if !old.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let moved = match install::rename(&update.app, &failed) {
        Ok(()) => true,
        // gone altogether: all the more reason
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if let Err(e) = install::rename(&old, &update.app) {
        if moved {
            let _ = install::rename(&failed, &update.app);
        }
        return Err(e);
    }
    let _ = File::create(update.staging.join(UNDONE_FILE));
    install::refresh(&update.app);
    Ok(())
}

/// Shows the question, in front: nobody opened this process, so its window
/// would come up behind the others.
fn show(ui: &RecoveryWindow) {
    if let Err(e) = ui.show() {
        eprintln!("lyra: could not ask about the update: {e}");
        let _ = slint::quit_event_loop();
        return;
    }
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(200), move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().with_winit_window(|window| {
                window.focus_window();
                window.request_user_attention(Some(UserAttentionType::Critical));
            });
        }
    });
}

/// Asks whether to go back, and does. `status` is how the new version was
/// doing last; the question follows as that changes, and goes away if it
/// turns out to work.
fn ask(trial: Trial, status: Status, lock: File) -> Result<(), slint::PlatformError> {
    let settings = Settings::load();
    i18n::select(i18n::resolve(&settings.language));
    let ui = RecoveryWindow::new()?;
    ui.global::<Flags>().set_unstable(build_info::UNSTABLE);
    let theme = ui.global::<Theme>();
    theme.set_serif_covers_language(i18n::serif_covers_current());
    theme.set_translated(i18n::current() != i18n::ENGLISH);
    theme.set_mode(settings.theme_mode.clamp(0, 2));
    theme.set_accent_index(settings.accent);
    theme.set_custom_accent(settings.custom_accent);
    font::apply(&theme, settings.font);
    theme.set_reduce_motion(settings.reduce_motion);
    motion::apply(settings.reduce_motion);
    ui.set_failed_version(trial.update.pending.to.clone().into());
    ui.set_previous_version(trial.update.pending.from.clone().into());
    ui.set_silent(status == Status::Silent);

    let staging = trial.update.staging.clone();
    let trial = Rc::new(RefCell::new(trial));
    // since when it's been waiting without asking
    let waiting: Rc<Cell<Option<Instant>>> = Rc::default();

    let weak = ui.as_weak();
    let restored = trial.clone();
    ui.on_restore(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut trial = restored.borrow_mut();
        // it came to at the last moment
        if trial.status() == Status::Works {
            let _ = slint::quit_event_loop();
            return;
        }
        let result = trial.force_quit().and_then(|()| {
            ui.set_silent(false);
            undo(&trial.update)
        });
        match result {
            Ok(()) => {
                updates::Record::did_not_start(&trial.update.pending.to);
                if let Err(e) = launch(&trial.update.app, false) {
                    eprintln!("lyra: could not open the previous version: {e}");
                }
                let _ = slint::quit_event_loop();
            }
            Err(e) => ui.set_error(tr!("The previous version could not be restored: {}", e).into()),
        }
    });
    let lock = Cell::new(Some(lock));
    ui.on_try_again(move || {
        // the same again, from the start, in a new process
        drop(lock.take());
        let watcher = install::executable(&staging.join(OLD));
        if let Err(e) = detached(Command::new(watcher).arg(WATCH_ARG)).spawn() {
            eprintln!("lyra: could not try again: {e}");
        }
        let _ = slint::quit_event_loop();
    });
    let weak = ui.as_weak();
    let since = waiting.clone();
    ui.on_keep_waiting(move || {
        since.set(Some(Instant::now()));
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
        }
    });
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        match weak.upgrade() {
            // no answer is no reason to stop watching
            Some(ui) if ui.get_silent() => ui.invoke_keep_waiting(),
            // Both versions stay where they are. The new one has itself
            // watched again the next time it's opened.
            _ => {
                let _ = slint::quit_event_loop();
            }
        }
        CloseRequestResponse::HideWindow
    });

    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, POLL, move || {
        let Some(ui) = weak.upgrade() else { return };
        // busy going back
        let Ok(mut trial) = trial.try_borrow_mut() else { return };
        match trial.status() {
            // also if it was opened by hand in the meantime
            Status::Works => {
                let _ = slint::quit_event_loop();
            }
            Status::Ended if ui.get_silent() => {
                ui.set_silent(false);
                waiting.set(None);
                show(&ui);
            }
            Status::Silent if waiting.get().is_some_and(|since| since.elapsed() >= MORE_PATIENCE) => {
                waiting.set(None);
                show(&ui);
            }
            _ => {}
        }
    });
    show(&ui);
    // it goes on while the window is hidden
    slint::run_event_loop_until_quit()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An installed app and the staging folder of an update to it.
    struct Fixture {
        dir: tempfile::TempDir,
        update: Watched,
    }

    /// What an "app" is, in these tests: a program, in a bundle on macOS.
    fn make_app(path: &Path, content: &str) {
        let program = install::executable(path);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, content).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn content(path: &Path) -> String {
        fs::read_to_string(install::executable(path)).unwrap()
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join(format!("{STAGING_PREFIX}00"));
        fs::create_dir(&staging).unwrap();
        make_app(&dir.path().join("My Lyra.app"), "new");
        make_app(&staging.join(OLD), "old");
        Pending { from: "0.9.0".into(), to: "0.9.1".into(), app: "My Lyra.app".into() }.save(&staging).unwrap();
        let update = Watched::from_old(&staging.join(OLD)).unwrap();
        assert_eq!(update.app, dir.path().join("My Lyra.app"));
        Fixture { dir, update }
    }

    fn make_stale(path: &Path) {
        let then = SystemTime::now() - STALE_AFTER * 2;
        let mut options = File::options();
        #[cfg(not(windows))]
        options.read(true);
        // Windows only opens a folder when asked to with this flag, and only
        // changes its times with this right.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_WRITE_ATTRIBUTES: u32 = 0x0000_0100;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            options.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
        }
        options.open(path).unwrap().set_modified(then).unwrap();
    }

    #[test]
    fn goes_back_to_the_previous_version() {
        let f = fixture();
        undo(&f.update).unwrap();
        assert_eq!(content(&f.update.app), "old");
        assert_eq!(content(&f.update.staging.join(FAILED)), "new");
        // the restored version removes the rest, right away
        assert_eq!(unconfirmed(&f.update.app, "0.9.0"), None);
        clean_up(&f.update.app, "0.9.0");
        assert!(!f.update.staging.exists() && f.update.app.exists());
    }

    #[test]
    fn goes_back_even_if_the_new_version_is_gone() {
        let f = fixture();
        fs::rename(&f.update.app, f.dir.path().join("elsewhere")).unwrap();
        undo(&f.update).unwrap();
        assert_eq!(content(&f.update.app), "old");
    }

    #[test]
    fn without_the_previous_version_nothing_changes() {
        let f = fixture();
        fs::rename(f.update.staging.join(OLD), f.dir.path().join("elsewhere")).unwrap();
        assert!(undo(&f.update).is_err());
        assert_eq!(content(&f.update.app), "new");
    }

    #[test]
    fn only_the_new_version_confirms() {
        let f = fixture();
        assert_eq!(unconfirmed(&f.update.app, "0.9.1").as_ref(), Some(&f.update.staging));
        assert_eq!(unconfirmed(&f.update.app, "0.9.0"), None);
        assert_eq!(unconfirmed(&f.dir.path().join("Other.app"), "0.9.1"), None);
        File::create(f.update.staging.join(OK_FILE)).unwrap();
        assert_eq!(unconfirmed(&f.update.app, "0.9.1"), None);
    }

    #[test]
    fn keeps_the_previous_version_until_it_is_unneeded() {
        let f = fixture();
        // however old, while nobody knows whether the new version works
        make_stale(&f.update.staging);
        for version in ["0.9.1", "0.9.0"] {
            clean_up(&f.update.app, version);
            assert!(f.update.staging.join(OLD).exists());
        }
        // replaced by hand since
        clean_up(&f.update.app, "0.9.2");
        assert!(!f.update.staging.exists());

        // confirmed: right away
        let f = fixture();
        File::create(f.update.staging.join(OK_FILE)).unwrap();
        clean_up(&f.update.app, "0.9.1");
        assert!(!f.update.staging.exists() && f.update.app.exists());
    }

    #[test]
    fn keeps_folders_it_knows_nothing_about() {
        let f = fixture();
        // the only copy, left by a version that didn't write what it was doing
        fs::remove_file(f.update.staging.join(PENDING_FILE)).unwrap();
        make_stale(&f.update.staging);
        clean_up(&f.update.app, "0.9.2");
        assert!(f.update.staging.exists());
        // an update that's running now; later, one that was cut short
        fs::remove_dir_all(f.update.staging.join(OLD)).or_else(|_| fs::remove_file(f.update.staging.join(OLD))).unwrap();
        clean_up(&f.update.app, "0.9.1");
        assert!(f.update.staging.exists());
        make_stale(&f.update.staging);
        clean_up(&f.update.app, "0.9.1");
        assert!(!f.update.staging.exists());
    }

    #[test]
    fn only_watches_from_a_staging_folder() {
        let f = fixture();
        assert!(Watched::from_old(&f.update.app).is_none());
        for app in ["../Lyra.app", "/Applications/Lyra.app", "a/b", "..", ""] {
            Pending { app: app.into(), ..f.update.pending.clone() }.save(&f.update.staging).unwrap();
            assert!(Watched::from_old(&f.update.staging.join(OLD)).is_none(), "{app}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn tells_a_crash_from_a_working_version() {
        let run = |script: &str, f: &Fixture| {
            let child = Command::new("/bin/sh").args(["-c", script, "sh"]).arg(&f.update.staging).spawn();
            Trial::new(child, f.update.clone()).wait(Duration::from_secs(20)) == Status::Works
        };
        assert!(!run("exit 1", &fixture()));
        assert!(!run("kill -SEGV $$", &fixture()));
        // ending by itself, without a word, isn't working either
        assert!(!run("exit 0", &fixture()));
        assert!(run("touch \"$1/ok\"", &fixture()));
        assert!(run("sleep 0.5; touch \"$1/ok\"; sleep 0.5", &fixture()));
        let mut missing = Trial::new(Command::new("/nonexistent").spawn(), fixture().update);
        assert_eq!(missing.wait(Duration::from_secs(20)), Status::Ended);
    }

    /// Not a test, but what the next one runs as the app.
    #[cfg(unix)]
    #[test]
    #[ignore = "only does something when another test starts it"]
    fn stays_open() {
        if std::env::var_os("LYRA_TEST_STAY_OPEN").is_some() {
            thread::sleep(Duration::from_secs(60));
        }
    }

    #[cfg(unix)]
    #[test]
    fn notices_a_frozen_version_and_can_end_it() {
        let f = fixture();
        // A real program where the app's would be, as it's looked up by path.
        // It's a copy of this one: the system's own, such as `sleep`, don't
        // run under another name or in another place everywhere.
        let program = install::executable(&f.update.app);
        fs::remove_file(&program).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let child = Command::new(&program)
            .args(["--ignored", "--exact", "gui::rollback::tests::stays_open"])
            .env("LYRA_TEST_STAY_OPEN", "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id().to_string();
        // as frozen as it gets
        assert!(Command::new("/bin/kill").args(["-STOP", &pid]).status().unwrap().success());

        let mut trial = Trial::new(Ok(child), f.update.clone());
        assert_eq!(trial.wait(Duration::from_millis(300)), Status::Silent);
        // the child is this test's own, so it has to be waited for as well
        #[cfg(target_os = "macos")]
        {
            assert_eq!(processes(&f.update.app), [pid.clone()]);
            let mut child = trial.child.take().unwrap();
            let waiting = thread::spawn(move || child.wait().unwrap());
            trial.force_quit().unwrap();
            assert!(!waiting.join().unwrap().success());
        }
        #[cfg(not(target_os = "macos"))]
        trial.force_quit().unwrap();
        assert_eq!(trial.status(), Status::Ended);
        undo(&trial.update).unwrap();
        assert_eq!(content(&f.update.app), "old");
    }

    #[test]
    fn has_itself_watched_unless_it_already_is() {
        let f = fixture();
        let staging = &f.update.staging;
        let from = |version: &str| Pending { from: version.into(), ..f.update.pending.clone() }.save(staging).unwrap();
        // Other tests start programs in the meantime, and until such a one
        // runs, it holds on to the files open here, and so to the lock.
        let soon_needs_watcher = || {
            let start = Instant::now();
            while !needs_watcher(staging, false) {
                if start.elapsed() > Duration::from_secs(5) {
                    return false;
                }
                thread::sleep(Duration::from_millis(10));
            }
            true
        };
        // the fixture's 0.9.0 wouldn't say that it's watching: no telling
        assert!(!needs_watcher(staging, false));
        from("0.12.1");
        assert!(!needs_watcher(staging, false));
        for version in ["0.13.0", "0.13.1", "1.0.0"] {
            from(version);
            assert!(soon_needs_watcher(), "{version}");
            assert!(!needs_watcher(staging, true), "{version}");
        }
        let watching = lock(staging, Duration::from_secs(5)).unwrap();
        assert!(!needs_watcher(staging, false));
        // one watcher at a time
        assert!(lock(staging, Duration::from_millis(50)).is_none());
        drop(watching);
        assert!(soon_needs_watcher());
        assert!(lock(staging, Duration::from_secs(5)).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn runs_unwatched_if_the_watcher_does_not_start() {
        let f = fixture();
        let old = install::executable(&f.update.staging.join(OLD));
        fs::write(&old, "#!/bin/sh\nexit 1\n").unwrap();
        assert!(!watch_again(&f.update.staging));
        fs::remove_file(&old).unwrap();
        assert!(!watch_again(&f.update.staging));
    }

    #[cfg(unix)]
    #[test]
    fn waits_for_the_other_end() {
        let mut child = Command::new("/bin/sh").args(["-c", "sleep 0.3"]).stdout(Stdio::piped()).spawn().unwrap();
        let start = std::time::Instant::now();
        wait_for_end(child.stdout.take().unwrap(), Duration::from_secs(20));
        assert!((Duration::from_millis(250)..Duration::from_secs(10)).contains(&start.elapsed()));
        child.wait().unwrap();
    }
}
