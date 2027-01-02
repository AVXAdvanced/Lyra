//! Slint frontend. All state lives here; the `.slint` files only render it.

mod accent;
mod build_info;
mod dev;
mod font;
mod groups;
mod history;
mod home;
mod i18n;
mod install;
mod key_screens;
mod keys;
mod motion;
mod notes;
mod owner;
mod quitting;
mod rollback;
mod settings;
#[cfg(target_os = "macos")]
mod touchbar;
mod updates;
mod wordmark;
#[cfg(debug_assertions)]
mod tour;
#[cfg(debug_assertions)]
mod show;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, TimeZone, Weekday};
use lyra::release::Importance;
use lyra::{EXTENSION, EncryptOptions, Lock, LyraError, PackageKind, PublicKey, SecretString, Unlock};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use history::{OpenError, Record, Store};
use i18n::{tr, trc, trn};
use keys::{Keyring, Secrets};
use settings::{MIN_PASSWORD, Settings};
use updates::{Blocked, Failure, Found, Problem, Release, Trigger};

slint::include_modules!();

pub use rollback::handle_args;

/// Explains how History is protected and what to do when it can't be kept.
/// Points at the repository until that page is written.
const HISTORY_HELP_URL: &str = updates::REPO_URL;

/// How many of a package's items History lists before "and N more".
const HISTORY_ITEMS_SHOWN: usize = 12;

fn reveal_label() -> String {
    #[cfg(target_os = "macos")]
    return tr!("Show in Finder");
    #[cfg(target_os = "windows")]
    return tr!("Show in Explorer");
    #[cfg(all(unix, not(target_os = "macos")))]
    return tr!("Open folder");
}

struct State {
    home: home::Home,
    settings: Settings,
    /// What the Updates page shows for real; the mock never touches this.
    update: UpdateStatus,
    /// The last successful check, as saved on disk.
    update_record: updates::Record,
    /// The check that's running, if any.
    update_check: Option<RunningCheck>,
    /// Checks that failed in a row, so automatic ones back off.
    update_failures: updates::Failures,
    /// Set while an update is being installed; setting the flag cancels it.
    install_cancel: Option<Arc<AtomicBool>>,
    /// The reminder about an important update has been shown this session.
    important_warned: bool,
    history: HistoryState,
    history_query: String,
    /// `Err` holds why the key list couldn't be read.
    keys: Result<Keyring, String>,
    /// The key dialog that's open, with whatever it needs to finish.
    dialog: Option<key_screens::Dialog>,
    /// What the open "Delete key" / "Remove contact" confirmation is about.
    ask: Option<key_screens::Ask>,
    /// A decryption waiting to hear whether to keep files that couldn't be
    /// marked as downloaded. Dropping it counts as no.
    unmarked_answer: Option<mpsc::Sender<bool>>,
    flash_serial: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            home: home::Home::default(),
            settings: Settings::default(),
            update: UpdateStatus::default(),
            update_record: updates::Record::default(),
            update_check: None,
            update_failures: updates::Failures::default(),
            install_cancel: None,
            important_warned: false,
            history: HistoryState::default(),
            history_query: String::new(),
            keys: Err(String::new()),
            dialog: None,
            ask: None,
            unmarked_answer: None,
            flash_serial: 0,
        }
    }
}

#[derive(Default)]
enum HistoryState {
    #[default]
    Off,
    Opening,
    Ready(Store),
    /// No safe place for the key: a sentence for the UI, and the system's
    /// own error text.
    Unavailable { reason: String, detail: String },
    /// The history exists but can't be decrypted.
    Unreadable,
}

#[derive(Default, Clone)]
enum UpdateStatus {
    #[default]
    NotChecked,
    Checking,
    UpToDate,
    Available(Release),
    Failed(String),
}

impl UpdateStatus {
    fn from_record(record: &updates::Record) -> Self {
        match (&record.latest, record.checked_at) {
            (Some(r), _) => Self::Available(r.clone()),
            (None, 0) => Self::NotChecked,
            (None, _) => Self::UpToDate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckReason {
    /// The user pressed "Check for updates".
    Manual,
    /// Lyra looks by itself; skipped unless one is due.
    Auto(Trigger),
}

struct RunningCheck {
    /// Pressing "Check now" during an automatic check turns it into a manual one.
    reason: CheckReason,
    /// Whether it looks for pre-releases too.
    prereleases: bool,
}

struct App {
    ui: slint::Weak<AppWindow>,
    model: Rc<VecModel<StagedItem>>,
    list_rows: Rc<VecModel<ListRow>>,
    history_model: Rc<VecModel<HistoryEntry>>,
    lock_model: Rc<VecModel<LockChoice>>,
    state: RefCell<State>,
    /// Kept alive: on Linux, copied text disappears when its clipboard closes.
    clipboard: RefCell<Option<arboard::Clipboard>>,
}

thread_local! {
    // Lets callbacks posted from worker threads find the app again.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&Rc<App>)) {
    let app = APP.with(|a| a.borrow().clone());
    if let Some(app) = app {
        f(&app);
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    #[cfg(debug_assertions)]
    show::check_name();

    // Started by "Run roundtrip tests": run them before the window opens.
    let roundtrip = dev::requested().then(dev::run_roundtrip);

    // this may be the first run of an update, with the previous version
    // watching how it goes
    let Some(first_run) = rollback::Run::start() else { return Ok(()) };

    let ui = AppWindow::new()?;
    let flags = ui.global::<Flags>();
    flags.set_updates(build_info::UPDATES);
    flags.set_auto_updates(build_info::AUTO_UPDATES);
    flags.set_allow_prerelease(build_info::ALLOW_PRERELEASE);
    flags.set_unstable(build_info::UNSTABLE);
    flags.set_dev_options(build_info::DEV_OPTIONS);
    // matches Lyra's window to its menu entry (scripts/linux/lyra.desktop)
    #[cfg(target_os = "linux")]
    let _ = slint::set_xdg_app_id("io.github.avxadvanced.lyra");
    let model = Rc::new(VecModel::<StagedItem>::default());
    ui.set_items(ModelRc::from(model.clone()));
    let list_rows = Rc::new(VecModel::<ListRow>::default());
    ui.set_list_rows(ModelRc::from(list_rows.clone()));
    let history_model = Rc::new(VecModel::<HistoryEntry>::default());
    ui.set_history(ModelRc::from(history_model.clone()));
    let lock_model = Rc::new(VecModel::<LockChoice>::default());
    ui.set_lock_choices(ModelRc::from(lock_model.clone()));

    let mut settings = Settings::load();
    // turned on in a Lyra that had them
    settings.dev_options &= build_info::DEV_OPTIONS;
    // the debug tour shows History whatever the setting; it has its own
    settings.keep_history |= tour_active();
    // before any text is made, so it all comes out in the right language
    i18n::select(i18n::resolve(&settings.language));
    ui.set_language_follow_system(settings.language.is_empty());
    let theme = ui.global::<Theme>();
    theme.set_serif_covers_language(i18n::serif_covers_current());
    theme.set_translated(i18n::current() != i18n::ENGLISH);
    theme.set_mode(settings.theme_mode.clamp(0, 2));
    theme.set_accent_index(settings.accent);
    theme.set_custom_accent(settings.custom_accent);
    font::apply(&theme, settings.font);
    accent::connect(&ui);
    ui.set_reduce_motion(settings.reduce_motion);
    motion::apply(settings.reduce_motion);
    ui.set_playable_strings(settings.playable_strings);
    ui.set_clear_after(settings.clear_after);
    ui.set_reveal_after(settings.reveal_after);
    ui.set_save_on_desktop(settings.save_on_desktop);
    ui.set_extract_on_desktop(settings.extract_on_desktop);
    ui.set_password_limit(settings.password_limit);
    let update_checks = settings.update_checks && build_info::AUTO_UPDATES;
    ui.set_update_checks(update_checks);
    let prereleases = settings.update_prereleases && build_info::ALLOW_PRERELEASE;
    ui.set_update_prereleases(prereleases);
    ui.set_keep_history(settings.keep_history);
    ui.set_history_names(settings.history_names);
    ui.set_history_keep(settings.history_keep.clamp(0, 2));
    ui.set_reveal_label(reveal_label().into());
    let keep_history = settings.keep_history;
    ui.set_dev_options(settings.dev_options);
    ui.set_roundtrip_available(dev::roundtrip_available());
    let check_at_startup = update_checks;
    // without updates, not even what an earlier Lyra found is shown
    let mut update_record = if build_info::UPDATES { updates::Record::load() } else { updates::Record::default() };
    if !prereleases {
        update_record.forget_prerelease();
    }
    let update = UpdateStatus::from_record(&update_record);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_version_image(wordmark::version_image(env!("CARGO_PKG_VERSION"), build_info::UNSTABLE));
    ui.set_build_commit(build_info::COMMIT.into());
    ui.set_build_date(build_info::COMMIT_DATE.into());
    ui.set_build_development(build_info::DEVELOPMENT);
    ui.set_build_system(build_info::system().into());
    ui.set_build_rustc(build_info::RUSTC.into());
    let libraries: Vec<Library> =
        build_info::main_libraries().map(|(name, version)| Library { name: name.into(), version: version.into() }).collect();
    ui.set_libraries(slint::ModelRc::new(slint::VecModel::from(libraries)));
    ui.set_other_libraries(build_info::other_libraries().into());
    ui.set_config_path(Settings::path().map(|p| display_path(&p)).unwrap_or_default().into());

    let app = Rc::new(App {
        ui: ui.as_weak(),
        model,
        list_rows,
        history_model,
        lock_model,
        state: RefCell::new(State { settings, keys: open_keyring(), update, update_record, ..Default::default() }),
        clipboard: RefCell::new(None),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.refresh();
    app.refresh_keys();
    app.show_language();
    home::connect(&ui);
    key_screens::connect(&ui);
    if keep_history {
        app.open_history();
    } else {
        app.refresh_history();
    }

    ui.on_settings_changed(|| with_app(|app| app.save_settings()));
    ui.on_copy_build_info(|| with_app(|app| app.copy_build_info()));
    ui.on_open_page(|page| open_url(&page_url(page)));
    ui.on_ask_page(|page| with_app(|app| app.ask_github_link(&page_url(page))));
    ui.on_open_github_link(|| with_app(|app| open_url(&app.ui().get_github_link())));
    ui.on_open_settings_file(open_settings_file);
    ui.on_check_updates(|| with_app(|app| app.check_updates(CheckReason::Manual)));
    ui.on_updates_shown(|| with_app(|app| app.updates_shown()));
    ui.on_prereleases_changed(|| {
        with_app(|app| {
            app.save_settings();
            if !app.ui().get_update_prereleases() {
                let mut st = app.state.borrow_mut();
                st.update_record.forget_prerelease();
                st.update_record.save();
                st.update = UpdateStatus::from_record(&st.update_record);
            }
            app.show_update_status();
            // what's on offer may have changed: look again now
            app.check_updates(CheckReason::Manual);
        })
    });
    // Only web pages, and only after showing the address: nothing vouches for
    // the notes, which come from GitHub and are cached on disk, and a link's
    // text can say anything.
    ui.on_ask_note_link(|url| {
        if let Some(url) = notes::safe_url(&url) {
            with_app(|app| {
                let ui = app.ui();
                ui.set_note_link(url.into());
                ui.set_confirm_kind(13);
                ui.set_confirm_open(true);
            });
        }
    });
    ui.on_open_note_link(|url| {
        if let Some(url) = notes::safe_url(&url) {
            open_url(&url);
        }
    });
    ui.on_download_update(|| with_app(|app| app.download_update()));
    ui.on_install_cancel(|| {
        with_app(|app| {
            if let Some(cancel) = &app.state.borrow().install_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            app.ui().set_install_detail(tr!("Cancelling…").into());
        })
    });
    ui.on_install_close(|| with_app(|app| app.ui().set_install_open(false)));
    ui.on_install_download(|| {
        with_app(|app| {
            app.ui().set_install_open(false);
            app.ask_release_page();
        })
    });
    ui.on_mock_update_changed(|| {
        with_app(|app| {
            app.show_update_status();
            // the messages the real ones would bring up
            let ui = app.ui();
            let Some(mock) = mock_updates(&ui) else { return };
            if ui.get_confirm_open() {
                return;
            }
            if mock.blocked.is_some_and(|b| b.problem.is_serious()) {
                ui.set_confirm_kind(12);
                ui.set_confirm_open(true);
            } else if mock.latest.is_some_and(|r| r.importance == Importance::Important) {
                ui.set_confirm_kind(11);
                ui.set_confirm_open(true);
            }
        })
    });
    ui.on_history_shown(|| with_app(|app| app.refresh_history()));
    ui.on_history_search(|query| {
        with_app(|app| {
            app.state.borrow_mut().history_query = query.to_string();
            app.refresh_history();
        })
    });
    ui.on_history_decrypt(|id| with_app(|app| app.history_decrypt(id as u64)));
    ui.on_history_reveal(|id| with_app(|app| app.history_reveal(id as u64)));
    ui.on_history_remove(|id| with_app(|app| app.edit_history(|s| s.remove(id as u64))));
    ui.on_clear_history(|| with_app(|app| app.clear_history()));
    ui.on_history_off(|| with_app(|app| app.history_off()));
    ui.on_history_start_over(|| with_app(|app| app.history_start_over()));
    ui.on_history_retry(|| with_app(|app| app.history_retry()));
    ui.on_language_chosen(|code| with_app(|app| app.set_language(code.to_string())));
    ui.on_language_follow_changed(|| {
        with_app(|app| {
            // Switching "Match the system" off keeps the language in use.
            let setting = if app.ui().get_language_follow_system() { String::new() } else { i18n::current().to_string() };
            app.set_language(setting);
        })
    });
    #[cfg(debug_assertions)]
    show::connect(&ui);
    ui.on_run_roundtrip(|| {
        with_app(|app| app.save_settings());
        match dev::relaunch_for_roundtrip() {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => eprintln!("lyra: could not relaunch for the roundtrip tests: {e}"),
        }
    });
    if let Some(result) = roundtrip {
        ui.set_notice_heading(if result.passed { tr!("Roundtrip tests passed") } else { tr!("Roundtrip tests failed") }.into());
        ui.set_notice_passed(result.passed);
        ui.set_notice_message(result.summary.into());
        ui.set_confirm_kind(8);
        ui.set_confirm_open(true);
    }
    app.show_update_status();
    app.warn_about_updates();
    if check_at_startup {
        app.check_updates(CheckReason::Auto(Trigger::Opened));
    }

    ui.window().on_close_requested(|| {
        let mut response = CloseRequestResponse::HideWindow;
        with_app(|app| response = app.close_requested());
        response
    });
    ui.on_quit_confirmed(|| {
        let _ = slint::quit_event_loop();
    });
    #[cfg(target_os = "macos")]
    quitting::stop_job_at_exit();
    if let Some(records) = quitting::Unfinished::folder().filter(|_| !tour_active()) {
        thread::spawn(move || quitting::clean_up(&records));
    }

    #[cfg(target_os = "macos")]
    touchbar::connect(&ui);

    // Slint has no OS-level file drop yet, so listen to winit directly.
    ui.window().on_winit_window_event(|_window, event| {
        match event {
            WindowEvent::HoveredFile(_) => with_app(|app| app.set_drag_over(true)),
            WindowEvent::HoveredFileCancelled => with_app(|app| app.set_drag_over(false)),
            WindowEvent::DroppedFile(path) => with_app(|app| app.queue_drop(path.clone())),
            // back after a while, perhaps after sleep: don't wait for the timer
            WindowEvent::Focused(true) => {
                with_app(|app| app.background_update_check());
                // on Windows, Slint goes back to the system's choice of
                // motion right after this
                #[cfg(windows)]
                slint::Timer::single_shot(Duration::ZERO, || with_app(|app| motion::apply(app.ui().get_reduce_motion())));
                return EventResult::Propagate;
            }
            _ => return EventResult::Propagate,
        }
        EventResult::PreventDefault
    });

    // Kept alive until the window closes.
    let recheck = slint::Timer::default();
    recheck.start(slint::TimerMode::Repeated, updates::TICK, || {
        with_app(|app| app.background_update_check())
    });

    #[cfg(debug_assertions)]
    {
        tour::start_if_requested();
        tour::start_home_if_requested();
        tour::start_groups_if_requested();
        show::start_if_requested();
    }

    first_run.window_ready();
    let result = ui.run();
    first_run.finish(result.is_ok());
    quitting::stop_job();
    result
}

impl App {
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("UI outlives the app state")
    }

    /// Whether the window may close. Not without asking while a package is
    /// being made or opened, but closing it again counts as the answer.
    fn close_requested(&self) -> CloseRequestResponse {
        let ui = self.ui();
        if ui.get_phase() != Phase::Working || ui.get_quit_open() || tour_active() {
            return CloseRequestResponse::HideWindow;
        }
        ui.set_quit_open(true);
        CloseRequestResponse::KeepWindowShown
    }

    /// Looks for a newer release in the background. Automatic checks only
    /// go out when one is due (see `updates::is_due`); asking always does,
    /// unless a check is already running, which then counts as asked for.
    /// Every check starts here, so without updates there are none.
    fn check_updates(&self, reason: CheckReason) {
        if !build_info::UPDATES || (!build_info::AUTO_UPDATES && reason != CheckReason::Manual) {
            return;
        }
        let prereleases = self.ui().get_update_prereleases();
        let start = {
            let mut st = self.state.borrow_mut();
            if let CheckReason::Auto(trigger) = reason {
                let now = Local::now().timestamp();
                if tour_active()
                    || st.update_check.is_some()
                    || st.install_cancel.is_some()
                    || !updates::is_due(trigger, now, st.update_record.checked_at, st.update_failures)
                {
                    return;
                }
            }
            // An automatic check leaves what's on the Updates page alone.
            if reason == CheckReason::Manual || matches!(st.update, UpdateStatus::NotChecked) {
                st.update = UpdateStatus::Checking;
            }
            if let Some(running) = &mut st.update_check {
                running.reason = reason;
                false
            } else {
                st.update_check = Some(RunningCheck { reason, prereleases });
                true
            }
        };
        self.show_update_status();
        if start {
            thread::spawn(move || {
                let result = updates::check(env!("CARGO_PKG_VERSION"), prereleases);
                let _ = slint::invoke_from_event_loop(move || with_app(|app| app.update_checked(result)));
            });
        }
    }

    fn update_checked(&self, result: Result<Found, String>) {
        let now = Local::now().timestamp();
        let Some(RunningCheck { reason, prereleases }) = self.state.borrow_mut().update_check.take() else { return };
        // "Include pre-releases" was switched meanwhile: that's not the answer
        // to what's being asked now
        if prereleases != self.ui().get_update_prereleases() {
            return self.check_updates(CheckReason::Manual);
        }
        {
            let mut st = self.state.borrow_mut();
            match result {
                Ok(found) => {
                    st.update_record.update(now, found);
                    st.update_record.save();
                    st.update_failures = updates::Failures::default();
                    st.update = UpdateStatus::from_record(&st.update_record);
                }
                Err(e) => {
                    st.update_failures.add(now);
                    // A background check that fails keeps showing what the
                    // last good one found; only say so when the user asked,
                    // or when there's nothing else to show.
                    st.update = if reason == CheckReason::Manual || st.update_record.checked_at == 0 {
                        UpdateStatus::Failed(e)
                    } else {
                        UpdateStatus::from_record(&st.update_record)
                    };
                }
            }
        }
        self.show_update_status();
        self.warn_about_updates();
    }

    /// Runs every `updates::TICK` while Lyra is open, and when its window gets
    /// focus. With automatic checks on, a Lyra left open for days still
    /// hears about new releases; GitHub is only asked when a check is due.
    fn background_update_check(&self) {
        if self.ui().get_update_checks() {
            self.check_updates(CheckReason::Auto(Trigger::Background));
        }
    }

    /// The Updates page was opened: refresh "last checked", and look again
    /// if the user allows it and the last check wasn't just now.
    fn updates_shown(&self) {
        self.show_update_status();
        if self.ui().get_update_checks() {
            self.check_updates(CheckReason::Auto(Trigger::Opened));
        }
    }

    /// Pushes the update status to the UI. With a mock on, fake releases are
    /// shown instead, without forgetting the real result.
    fn show_update_status(&self) {
        let ui = self.ui();
        let mock = mock_updates(&ui);
        let st = self.state.borrow();
        let status = match &mock {
            Some(Found { latest: Some(r), .. }) => UpdateStatus::Available(r.clone()),
            Some(_) => UpdateStatus::UpToDate,
            None => st.update.clone(),
        };
        let (state, release, error) = match status {
            UpdateStatus::NotChecked => (0, None, String::new()),
            UpdateStatus::Checking => (1, None, String::new()),
            UpdateStatus::UpToDate => (2, None, String::new()),
            UpdateStatus::Available(r) => (3, Some(r), String::new()),
            UpdateStatus::Failed(e) => (4, None, e),
        };
        // The dot on the tabs follows what's known, not the page: it stays up
        // while a new check runs, and the mock shows it too.
        let (available, blocked) = match &mock {
            Some(m) => (m.latest.clone(), m.blocked.clone()),
            None => (st.update_record.latest.clone(), st.update_record.blocked.clone()),
        };
        // the message about it is out of date, too
        if blocked.is_none() && ui.get_confirm_kind() == 12 {
            ui.set_confirm_open(false);
        }
        ui.set_blocked_version(blocked.as_ref().map(|b| b.version.clone()).unwrap_or_default().into());
        ui.set_blocked_problem(match blocked.map(|b| b.problem) {
            // the second only in older records, and dropped on loading
            None | Some(Problem::DidNotStart) => 0,
            Some(Problem::NoManifest) => 1,
            Some(Problem::NoSignature) => 2,
            Some(Problem::BadSignature) => 3,
            Some(Problem::OtherSystem) => 4,
        });
        ui.set_update_available(available.is_some());
        ui.set_update_important(available.as_ref().is_some_and(|r| r.importance == Importance::Important));
        ui.set_available_version(available.map(|r| r.version).unwrap_or_default().into());
        let failure = match &release {
            Some(_) if mock.is_some() => ui.get_mock_failure(),
            Some(r) => match st.update_record.failure(&r.version) {
                Failure::None => 0,
                Failure::NotInstalled => 1,
                Failure::DidNotStart => 2,
            },
            None => 0,
        };
        let last = match st.update_record.checked_at {
            0 => tr!("never"),
            at => last_checked_text(at, Local::now()),
        };
        drop(st);
        ui.set_update_state(state);
        // Without a release, the last one's details stay: its button is still
        // there, disabled, during a new check, and while it fades out.
        if let Some(r) = release {
            // in the new version's colours, not this one's
            if ui.get_update_version() != r.version.as_str() || ui.get_update_unstable() != r.unstable {
                ui.set_update_version_image(wordmark::version_image(&r.version, r.unstable));
                ui.set_update_version(r.version.as_str().into());
                ui.set_update_unstable(r.unstable);
            }
            ui.set_update_date(r.date.as_str().into());
            ui.set_update_prerelease(r.prerelease);
            ui.set_update_failure(failure);
            ui.set_update_notes(ModelRc::new(VecModel::from(notes::blocks(&r.notes))));
            ui.set_update_importance(match r.importance {
                Importance::Important => 1,
                Importance::Manual => 2,
                _ => 0,
            });
            ui.set_update_installable(r.installable() && (mock.is_some() || install::supported()));
        }
        ui.set_update_error(error.into());
        ui.set_last_checked(last.into());
    }

    /// The release on offer: the real one, or the mock.
    fn offered_release(&self) -> Option<Release> {
        let ui = self.ui();
        if let Some(mock) = mock_updates(&ui) {
            return mock.latest;
        }
        match &self.state.borrow().update {
            UpdateStatus::Available(r) => Some(r.clone()),
            _ => None,
        }
    }

    /// Asks before opening a page on Lyra's GitHub, showing its address.
    fn ask_github_link(&self, url: &str) {
        let ui = self.ui();
        ui.set_github_link(url.into());
        ui.set_confirm_kind(7);
        ui.set_confirm_open(true);
    }

    fn ask_release_page(&self) {
        let Some(r) = self.offered_release() else { return };
        // also checked here: the cached copy on disk could have been edited
        self.ask_github_link(&updates::trusted_release_url(&r.url));
    }

    /// Update: installs the release from inside Lyra when it can, otherwise
    /// offers to open its page to download it by hand, as for manual releases.
    fn download_update(&self) {
        let ui = self.ui();
        let mock = mock_updates(&ui).is_some();
        let Some(release) = self.offered_release() else { return };
        if !(release.installable() && (mock || install::supported())) {
            self.ask_release_page();
            return;
        }
        if self.state.borrow().install_cancel.is_some() {
            ui.set_install_open(true);
            return;
        }
        ui.set_install_version(release.version.clone().into());
        ui.set_install_progress(0.0);
        ui.set_install_error(SharedString::new());
        ui.set_install_fallback(false);
        ui.set_install_open(true);
        // restarting would cut short a package being sealed or opened
        if ui.get_phase() == Phase::Working {
            self.install_failed(tr!("Lyra is still encrypting or decrypting. Try again when it has finished."), false);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.state.borrow_mut().install_cancel = Some(cancel.clone());
        self.install_step(install::Step::Preparing);
        if mock {
            self.mock_install(cancel);
            return;
        }
        let prereleases = ui.get_update_prereleases();
        thread::spawn(move || {
            let report = |step: install::Step| {
                let _ = slint::invoke_from_event_loop(move || with_app(|app| app.install_step(step)));
            };
            let result = install::install(&release, prereleases, &cancel, &report);
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.install_finished(result)));
        });
    }

    fn install_step(&self, step: install::Step) {
        let ui = self.ui();
        if self.state.borrow().install_cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return; // keeps saying "Cancelling…"
        }
        let (index, detail) = match step {
            install::Step::Preparing => (0, tr!("Checking the signature…")),
            install::Step::Downloading { done, total } => {
                ui.set_install_progress(if total == 0 { 0.0 } else { done as f32 / total as f32 });
                (1, tr!("{0} of {1}", human_bytes(done), human_bytes(total)))
            }
            install::Step::Verifying => (2, tr!("Checking the download…")),
            install::Step::Installing => (3, tr!("Replacing the previous version…")),
        };
        ui.set_install_step(index);
        ui.set_install_detail(detail.into());
    }

    fn install_finished(&self, result: Result<install::Installed, install::Error>) {
        match result {
            Ok(installed) => {
                let ui = self.ui();
                ui.set_install_step(4);
                ui.set_install_detail(SharedString::new());
                self.save_settings();
                if let Err(e) = install::relaunch(&installed) {
                    eprintln!("lyra: could not relaunch after updating: {e}");
                    self.install_failed(tr!("The update is installed. Quit Lyra and open it again to use it."), false);
                    ui.set_install_step(6);
                    return;
                }
                // long enough to read "Restarting"
                slint::Timer::single_shot(Duration::from_millis(700), || {
                    let _ = slint::quit_event_loop();
                });
            }
            Err(install::Error::Cancelled) => {
                self.state.borrow_mut().install_cancel = None;
                self.ui().set_install_open(false);
            }
            Err(install::Error::NotWritable) => self.install_went_wrong(
                tr!("Lyra cannot update itself in the folder it is installed in. Download the update and install it yourself."),
            ),
            Err(install::Error::Failed(e)) => self.install_went_wrong(e),
        }
    }

    /// Remembers that the update couldn't be installed, for a warning before
    /// the next try, and offers the download.
    fn install_went_wrong(&self, message: String) {
        let version = self.ui().get_install_version();
        self.state.borrow_mut().update_record.was_not_installed(&version);
        self.show_update_status();
        self.install_failed(message, true);
    }

    /// Shows why the update didn't install; `fallback` offers the download.
    fn install_failed(&self, message: String, fallback: bool) {
        self.state.borrow_mut().install_cancel = None;
        let ui = self.ui();
        ui.set_install_step(5);
        ui.set_install_error(message.into());
        ui.set_install_fallback(fallback);
    }

    /// Plays the progress window through with the mock release, without
    /// downloading or installing anything.
    fn mock_install(&self, cancel: Arc<AtomicBool>) {
        const TOTAL: u64 = 24 * 1024 * 1024;
        let timer = Rc::new(slint::Timer::default());
        let tick = Rc::new(std::cell::Cell::new(0u64));
        let keep = timer.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
            let n = tick.get() + 1;
            tick.set(n);
            with_app(|app| {
                if cancel.load(Ordering::Relaxed) {
                    keep.stop();
                    app.install_finished(Err(install::Error::Cancelled));
                    return;
                }
                match n {
                    ..10 => app.install_step(install::Step::Preparing),
                    10..70 => app.install_step(install::Step::Downloading { done: TOTAL * (n - 10) / 60, total: TOTAL }),
                    70..85 => app.install_step(install::Step::Verifying),
                    85..100 => app.install_step(install::Step::Installing),
                    _ => {
                        keep.stop();
                        app.install_failed(tr!("This was a mock update. Nothing was downloaded or installed."), false);
                    }
                }
            });
        });
    }

    /// Puts text on the clipboard; whether that worked.
    fn copy_text(&self, text: &str) -> bool {
        let mut clipboard = self.clipboard.borrow_mut();
        if clipboard.is_none() {
            *clipboard = arboard::Clipboard::new().ok();
        }
        clipboard.as_mut().is_some_and(|c| c.set_text(text.to_string()).is_ok())
    }

    /// Copies the build details; the button says how it went.
    fn copy_build_info(&self) {
        let copied = self.copy_text(&build_info::report());
        self.ui().set_build_copy_state(if copied { 1 } else { 2 });
    }

    /// Brings up what the user has to know about updates, one at a time: once
    /// for each release they shouldn't install, and once per session (so each
    /// time Lyra starts) that an important update is waiting.
    fn warn_about_updates(&self) {
        let ui = self.ui();
        if mock_updates(&ui).is_some() || tour_active() || ui.get_confirm_open() {
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            let version = st.update_record.blocked.as_ref().filter(|b| b.problem.is_serious()).map(|b| b.version.clone());
            if version.is_some() && version != st.update_record.warned {
                st.update_record.warned = version;
                st.update_record.save();
                drop(st);
                ui.set_confirm_kind(12);
                ui.set_confirm_open(true);
                return;
            }
        }
        let important = self.state.borrow().update_record.latest.as_ref().is_some_and(|r| r.importance == Importance::Important);
        if !important || self.state.borrow().important_warned {
            return;
        }
        self.state.borrow_mut().important_warned = true;
        ui.set_confirm_kind(11);
        ui.set_confirm_open(true);
    }

    fn save_settings(&self) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        let theme = ui.global::<Theme>();
        st.settings.theme_mode = theme.get_mode();
        st.settings.accent = theme.get_accent_index();
        st.settings.custom_accent = theme.get_custom_accent();
        st.settings.font = theme.get_font();
        let reduce_motion = ui.get_reduce_motion();
        if reduce_motion != st.settings.reduce_motion {
            motion::switch(reduce_motion);
        }
        st.settings.reduce_motion = reduce_motion;
        st.settings.playable_strings = ui.get_playable_strings();
        st.settings.clear_after = ui.get_clear_after();
        st.settings.reveal_after = ui.get_reveal_after();
        st.settings.save_on_desktop = ui.get_save_on_desktop();
        st.settings.extract_on_desktop = ui.get_extract_on_desktop();
        st.settings.password_limit = ui.get_password_limit();
        // forced off otherwise: keep the user's choice for a Lyra that allows it
        if build_info::AUTO_UPDATES {
            st.settings.update_checks = ui.get_update_checks();
        }
        if build_info::ALLOW_PRERELEASE {
            st.settings.update_prereleases = ui.get_update_prereleases();
        }
        st.settings.dev_options = ui.get_dev_options();

        let was_on = st.settings.keep_history;
        let had_names = st.settings.history_names;
        let old_days = st.settings.history_days();
        st.settings.keep_history = ui.get_keep_history();
        st.settings.history_names = ui.get_history_names();
        st.settings.history_keep = ui.get_history_keep();
        let (on, names, days) = (st.settings.keep_history, st.settings.history_names, st.settings.history_days());
        st.settings.save();
        drop(st);

        // Turning history off goes through `history_off`, which erases it.
        if on && !was_on {
            self.open_history();
        }
        if (had_names && !names) || days != old_days {
            self.edit_history(|s| {
                let pruned = s.prune(days, Local::now().timestamp());
                let forgot = !names && s.forget_names();
                pruned || forgot
            });
        }
    }

    // ---- language ----

    /// Saves the language setting (empty follows the system) and switches to it.
    fn set_language(&self, setting: String) {
        let follow = setting.is_empty();
        i18n::select(i18n::resolve(&setting));
        let ui = self.ui();
        let theme = ui.global::<Theme>();
        theme.set_serif_covers_language(i18n::serif_covers_current());
        theme.set_translated(i18n::current() != i18n::ENGLISH);
        {
            let mut st = self.state.borrow_mut();
            st.settings.language = setting;
            st.settings.save();
        }
        self.ui().set_language_follow_system(follow);
        self.retranslate();
    }

    /// Fills in the Language window and the row that opens it.
    fn show_language(&self) {
        let ui = self.ui();
        let current = i18n::current();
        let follow = ui.get_language_follow_system();
        // The rows stay in their usual order and only their `place` changes,
        // so the list can slide the language in use up to the top.
        let languages = i18n::languages();
        let current_index = languages.iter().position(|(code, _)| *code == current).unwrap_or(0);
        let rows: Vec<LanguageRow> = languages
            .into_iter()
            .enumerate()
            .map(|(i, (code, name))| LanguageRow {
                code: code.into(),
                name: name.into(),
                checked: i18n::checked(code),
                place: match i {
                    _ if i == current_index => 0,
                    _ if i < current_index => i as i32 + 1,
                    _ => i as i32,
                },
                // only worth a line when something's missing
                note: match i18n::progress(code) {
                    100.. => SharedString::new(),
                    percent => tr!("{}% translated", percent).into(),
                },
            })
            .collect();
        let system_note = match (i18n::system_language(), sys_locale::get_locale()) {
            (Some(code), _) => tr!("Your system language is {}.", i18n::name_of(code)),
            (None, Some(locale)) => tr!("Lyra is not available in your system language ({}), so English is used.", locale),
            (None, None) => tr!("Your system language could not be determined, so English is used."),
        };
        let name = i18n::name_of(current);
        ui.set_language_name(if follow { tr!("{}, matching the system", name) } else { name.to_string() }.into());
        ui.set_language_system_note(system_note.into());
        ui.set_language_current(current.into());
        // updated in place: new rows would appear at their places without sliding
        let model = ui.get_languages();
        if model.row_count() == rows.len() {
            for (i, row) in rows.into_iter().enumerate() {
                model.set_row_data(i, row);
            }
        } else {
            ui.set_languages(ModelRc::new(VecModel::from(rows)));
        }
    }

    /// After a language change: Slint translates its own text, but anything
    /// set from Rust is made again.
    fn retranslate(&self) {
        let ui = self.ui();
        self.show_language();
        ui.set_reveal_label(reveal_label().into());
        // the items' type tags are remade here too
        self.refresh();
        self.refresh_history();
        self.refresh_keys();
        self.show_update_status();
    }

    // ---- history ----

    /// Loads the history off the UI thread: reading the key can make the
    /// system ask for permission.
    fn open_history(&self) {
        {
            let mut st = self.state.borrow_mut();
            if matches!(st.history, HistoryState::Opening | HistoryState::Ready(_)) {
                return;
            }
            st.history = HistoryState::Opening;
        }
        self.refresh_history();
        let throwaway = throwaway_history_path();
        thread::spawn(move || {
            let result = match throwaway {
                Some(path) => Store::open_with(path, throwaway_history_key()),
                None => Store::open(),
            };
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.history_opened(result)));
        });
    }

    fn history_opened(&self, result: Result<Store, OpenError>) {
        let mut st = self.state.borrow_mut();
        if !st.settings.keep_history {
            // switched off while it was opening
            if let Ok(store) = result {
                report(store.erase());
            }
            st.history = HistoryState::Off;
        } else {
            st.history = match result {
                Ok(mut store) => {
                    let pruned = store.prune(st.settings.history_days(), Local::now().timestamp());
                    let forgot = !st.settings.history_names && store.forget_names();
                    if pruned || forgot {
                        report(store.save().map_err(|e| e.to_string()));
                    }
                    HistoryState::Ready(store)
                }
                Err(OpenError::NoKeychain { reason, detail }) => HistoryState::Unavailable { reason, detail },
                Err(OpenError::Unreadable) => HistoryState::Unreadable,
            };
        }
        drop(st);
        self.refresh_history();
    }

    /// Runs `f` on the open history and saves if it reports a change.
    fn edit_history(&self, f: impl FnOnce(&mut Store) -> bool) {
        let mut st = self.state.borrow_mut();
        if let HistoryState::Ready(store) = &mut st.history
            && f(store)
        {
            report(store.save().map_err(|e| e.to_string()));
        }
        drop(st);
        self.refresh_history();
    }

    /// Pushes the history (filtered by the search) to the UI. Also re-checks
    /// which packages are still where they were made.
    fn refresh_history(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        let (state, error, detail) = match &st.history {
            HistoryState::Opening => (0, "", ""),
            HistoryState::Ready(_) => (1, "", ""),
            HistoryState::Off => (2, "", ""),
            HistoryState::Unavailable { reason, detail } => (3, reason.as_str(), detail.as_str()),
            HistoryState::Unreadable => (4, "", ""),
        };
        let records: &[Record] = match &st.history {
            HistoryState::Ready(store) => &store.records,
            _ => &[],
        };
        let query = st.history_query.trim().to_lowercase();
        let now = Local::now();
        let rows: Vec<HistoryEntry> = records
            .iter()
            .filter(|r| query.is_empty() || history_matches(r, &query))
            .map(|r| history_row(r, now))
            .collect();

        ui.set_history_state(state);
        ui.set_history_error(error.into());
        ui.set_history_error_detail(detail.into());
        ui.set_history_total(records.len() as i32);
        let expanded = ui.get_history_expanded();
        if !rows.iter().any(|r| r.id == expanded) {
            ui.set_history_expanded(-1);
        }
        self.history_model.set_vec(rows);
    }

    fn history_package(&self, id: u64) -> Option<PathBuf> {
        match &self.state.borrow().history {
            HistoryState::Ready(store) => store.records.iter().find(|r| r.id == id).map(|r| r.package.clone()),
            _ => None,
        }
    }

    fn history_reveal(&self, id: u64) {
        match self.history_package(id) {
            Some(package) if package.is_file() => reveal_in_file_manager(&package),
            _ => self.refresh_history(),
        }
    }

    fn clear_history(&self) {
        self.state.borrow_mut().history_query.clear();
        self.ui().set_history_query(SharedString::new());
        self.edit_history(|s| {
            let had = !s.records.is_empty();
            s.records.clear();
            had
        });
    }

    /// Turns history off and deletes the list and its key.
    fn history_off(&self) {
        self.ui().set_keep_history(false);
        self.save_settings();
        let old = std::mem::take(&mut self.state.borrow_mut().history);
        match old {
            HistoryState::Ready(store) => report(store.erase()),
            // nothing open to erase through; remove whatever is on disk
            _ if throwaway_history_path().is_none() => report(history::erase_default()),
            _ => {}
        }
        self.state.borrow_mut().history_query.clear();
        self.ui().set_history_query(SharedString::new());
        self.refresh_history();
    }

    /// Tries the keychain again after it couldn't be used.
    fn history_retry(&self) {
        let mut st = self.state.borrow_mut();
        if !matches!(st.history, HistoryState::Unavailable { .. }) {
            return;
        }
        st.history = HistoryState::Off;
        drop(st);
        self.open_history();
    }

    /// After an unreadable history: delete it and begin a new one.
    fn history_start_over(&self) {
        if throwaway_history_path().is_none() {
            report(history::erase_default());
        }
        self.state.borrow_mut().history = HistoryState::Off;
        self.open_history();
    }
}

/// Reads the key list. The debug tour uses its own, with keys kept in memory.
fn open_keyring() -> Result<Keyring, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = tour::keys_path() {
        return Keyring::open(path, Secrets::memory());
    }
    let path = Keyring::default_path()
        .ok_or_else(|| tr!("Lyra could not find a folder for the key list."))?;
    Keyring::open(path, Secrets::System)
}

fn spawn_folder_size(id: i32, path: PathBuf) {
    thread::spawn(move || {
        let bytes = walkdir::WalkDir::new(&path)
            // several folders can be measured at once; don't run out of open files
            .max_open(10)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.folder_sized(id, bytes)));
    });
}

/// Short label for a file's type icon: "PDF", "DIR", "FILE"...
fn type_tag(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return trc!("icon", "DIR");
    }
    path.extension()
        .map(|x| x.to_string_lossy().to_uppercase())
        .filter(|x| !x.is_empty() && x.len() <= 5)
        .unwrap_or_else(|| trc!("icon", "FILE"))
}

/// Updates a model in place, row by row, so the UI keeps its elements (and
/// whatever is being typed or dragged in them) when nothing was added or
/// taken away.
fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

fn parent_of(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn display_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return Path::new("~").join(rest).display().to_string();
    }
    path.display().to_string()
}

/// A sentence for the user about what went wrong. File names in it, including
/// those in the system's own messages, can come from whoever made a package.
fn error_text(e: &LyraError) -> String {
    let text = match e {
        LyraError::NoInputs => tr!("There is nothing to encrypt."),
        LyraError::InputNotFound(p) => tr!("{} could not be found.", display_path(p)),
        LyraError::DuplicateName(name) => {
            tr!("Two items are named \u{201c}{}\u{201d}. Rename one, or put it in a folder.", name)
        }
        LyraError::InputChanged(p) => tr!("{} changed while it was being encrypted. Try again.", display_path(p)),
        LyraError::OutputExists(p) => tr!("{} already exists.", display_path(p)),
        LyraError::EmptyPassphrase => tr!("The password cannot be empty."),
        LyraError::NotAPackage => tr!("This is not a Lyra package."),
        LyraError::UnsupportedVersion(v) => {
            tr!("This package was created by a newer version of Lyra (format {}). Update Lyra to open it.", v)
        }
        LyraError::WrongPassphrase => tr!("Incorrect password."),
        LyraError::Corrupted => tr!("The package is damaged or has been tampered with."),
        LyraError::UnsafeEntry(entry) => {
            tr!("The package contains an unsafe item and was rejected: {}", entry)
        }
        LyraError::Declined => tr!("Cancelled. The extracted files were deleted."),
        LyraError::Cancelled => tr!("Cancelled."),
        LyraError::NeedsKey => tr!("This package is locked with a key, not a password."),
        LyraError::NeedsPassword => tr!("This package is locked with a password, not a key."),
        LyraError::NoMatchingKey => tr!("None of your keys can open this package."),
        LyraError::NoRecipients => tr!("Select at least one key."),
        LyraError::TooManyRecipients(most) => tr!("Select no more than {} keys.", most),
        LyraError::InvalidKey => tr!("This is not a valid key."),
        LyraError::NotAKeyFile => tr!("This is not a Lyra key file."),
        LyraError::UnsupportedKeyFile(v) => {
            tr!("This key file was created by a newer version of Lyra (format {}). Update Lyra to open it.", v)
        }
        LyraError::Crypto(detail) => tr!("Encryption error: {}", detail),
        LyraError::Io(err) => tr!("File error: {}", err),
    };
    text.chars().filter(|&c| lyra::is_safe_name_char(c)).collect()
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[i]) }
}

/// Explorer, by its full path. By name alone, a program called explorer.exe in
/// Lyra's own folder would be started instead, and that can be Downloads.
#[cfg(target_os = "windows")]
fn explorer() -> PathBuf {
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|p| p.is_absolute());
    windows.unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("explorer.exe")
}

fn reveal_in_file_manager(path: &Path) {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new(explorer()).arg(format!("/select,{}", path.display())).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(parent_of(path)).spawn();
}

/// Shows the settings file in the file manager. Before anything has been saved
/// it doesn't exist yet, so open the folder it will live in instead.
fn open_settings_file() {
    let Some(path) = Settings::path() else { return };
    if path.exists() {
        reveal_in_file_manager(&path);
    } else if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
        open_url(&dir.to_string_lossy());
    }
}

fn page_url(page: WebPage) -> String {
    match page {
        WebPage::Source => updates::REPO_URL.into(),
        WebPage::License => updates::LICENSE_URL.into(),
        WebPage::Readme => updates::README_URL.into(),
        WebPage::Translations => updates::TRANSLATIONS_URL.into(),
        WebPage::HistoryHelp => HISTORY_HELP_URL.into(),
        WebPage::Releases => updates::releases_url(),
        WebPage::InstalledRelease => updates::installed_release_url(),
    }
}

fn open_url(url: &str) {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    // Not `cmd /C start`: cmd would treat `&`, `|` and `^` in the URL or path
    // (e.g. a user folder named "Tom & Jerry") as commands.
    #[cfg(target_os = "windows")]
    let _ = Command::new(explorer()).arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

/// The debug tour keeps its history in its own folder with a throwaway key, so
/// it never touches the real history or keychain.
fn throwaway_history_path() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        tour::history_path()
    }
    #[cfg(not(debug_assertions))]
    {
        None
    }
}

#[cfg(debug_assertions)]
fn throwaway_history_key() -> age::pq::Identity {
    tour::history_key()
}

#[cfg(not(debug_assertions))]
fn throwaway_history_key() -> age::pq::Identity {
    unreachable!("there is no throwaway history outside debug builds")
}

fn report(result: Result<(), String>) {
    if let Err(e) = result {
        eprintln!("lyra: {e}");
    }
}

fn history_matches(r: &Record, query: &str) -> bool {
    file_name(&r.package).to_lowercase().contains(query)
        || display_path(&parent_of(&r.package)).to_lowercase().contains(query)
        || r.items.iter().any(|i| i.name.to_lowercase().contains(query))
}

fn history_row(r: &Record, now: DateTime<Local>) -> HistoryEntry {
    let missing = !r.package.is_file();
    let folder = display_path(&parent_of(&r.package));
    let detail = if missing {
        tr!("Moved or deleted. Last location: {}", folder)
    } else {
        let mut what = trn!("{n} item", "{n} items", r.item_count);
        if r.files as usize != r.item_count {
            what = trc!("items (files)", "{0} ({1})", what, trn!("{n} file", "{n} files", r.files));
        }
        trc!("history: items, size, folder", "{0}, {1}, in {2}", what, human_bytes(r.size), folder)
    };
    let items: Vec<HistoryItem> = r
        .items
        .iter()
        .take(HISTORY_ITEMS_SHOWN)
        .map(|i| HistoryItem {
            name: i.name.clone().into(),
            tag: type_tag(Path::new(&i.name), i.is_dir).into(),
            is_dir: i.is_dir,
            size: i.size.map(human_bytes).unwrap_or_default().into(),
        })
        .collect();
    HistoryEntry {
        id: r.id as i32,
        name: file_name(&r.package).into(),
        when: when_text(r.created, now).into(),
        detail: detail.into(),
        missing,
        items: ModelRc::new(VecModel::from(items)),
        more: r.items.len().saturating_sub(HISTORY_ITEMS_SHOWN) as i32,
        names_hidden: r.items.is_empty() && r.item_count > 0,
    }
}

/// "just now", "12 minutes ago", then as in [`when_text`]; the UI puts
/// "Last checked" in front where it needs to.
fn last_checked_text(at: i64, now: DateTime<Local>) -> String {
    let secs = (now.timestamp() - at).max(0);
    match secs / 60 {
        0 => tr!("just now"),
        1 => tr!("a minute ago"),
        m if m < 60 => trn!("{n} minute ago", "{n} minutes ago", m),
        _ => when_text(at, now),
    }
}

/// The fake releases picked in Development, if any.
fn mock_updates(ui: &AppWindow) -> Option<Found> {
    let latest = ui.get_mock_update().then(|| match ui.get_mock_importance() {
        1 => updates::mock(Importance::Important),
        2 => updates::mock(Importance::Manual),
        // one in a newer format: like a manual one, with no download known
        3 => Release { has_download: false, ..updates::mock(Importance::Manual) },
        _ => updates::mock(Importance::Normal),
    });
    let latest = latest.map(|r| Release { unstable: ui.get_mock_unstable(), ..r });
    let blocked: Option<Blocked> = match ui.get_mock_blocked() {
        1 => Some(updates::mock_blocked(Problem::NoManifest)),
        2 => Some(updates::mock_blocked(Problem::NoSignature)),
        3 => Some(updates::mock_blocked(Problem::BadSignature)),
        4 => Some(updates::mock_blocked(Problem::OtherSystem)),
        _ => None,
    };
    (latest.is_some() || blocked.is_some()).then_some(Found { latest, blocked, complete: true })
}

/// The debug tour, or a single screen of it (show.rs), runs offline: no automatic update checks.
fn tour_active() -> bool {
    cfg!(debug_assertions)
        && ["LYRA_TOUR", "LYRA_TOUR_HOME", "LYRA_TOUR_GROUPS", "LYRA_SHOW"].iter().any(|name| std::env::var_os(name).is_some())
}

/// "Today, 14:02", "Yesterday, 09:15", "Monday, 18:40", "3 Mar", "3 Mar 2025".
fn when_text(timestamp: i64, now: DateTime<Local>) -> String {
    let Some(t) = Local.timestamp_opt(timestamp, 0).single() else { return String::new() };
    let time = t.format("%H:%M").to_string();
    match (now.date_naive() - t.date_naive()).num_days() {
        0 => tr!("Today, {}", time),
        1 => tr!("Yesterday, {}", time),
        2..=6 => trc!("weekday, time", "{0}, {1}", weekday_name(t.weekday()), time),
        _ if t.year() == now.year() => trc!("date: day month", "{0} {1}", t.day(), month_name(t.month())),
        _ => date_text(timestamp),
    }
}

/// "3 Mar 2025".
fn date_text(timestamp: i64) -> String {
    let Some(t) = Local.timestamp_opt(timestamp, 0).single() else { return String::new() };
    trc!("date: day month year", "{0} {1} {2}", t.day(), month_name(t.month()), t.year())
}

fn weekday_name(day: Weekday) -> String {
    match day {
        Weekday::Mon => tr!("Monday"),
        Weekday::Tue => tr!("Tuesday"),
        Weekday::Wed => tr!("Wednesday"),
        Weekday::Thu => tr!("Thursday"),
        Weekday::Fri => tr!("Friday"),
        Weekday::Sat => tr!("Saturday"),
        Weekday::Sun => tr!("Sunday"),
    }
}

/// Abbreviated, as in "3 Mar".
fn month_name(month: u32) -> String {
    match month {
        1 => trc!("month", "Jan"),
        2 => trc!("month", "Feb"),
        3 => trc!("month", "Mar"),
        4 => trc!("month", "Apr"),
        5 => trc!("month", "May"),
        6 => trc!("month", "Jun"),
        7 => trc!("month", "Jul"),
        8 => trc!("month", "Aug"),
        9 => trc!("month", "Sep"),
        10 => trc!("month", "Oct"),
        11 => trc!("month", "Nov"),
        _ => trc!("month", "Dec"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system's messages can have names from inside a package in them.
    #[test]
    fn messages_lose_direction_overrides() {
        let name = "good\u{202e}gpj\n.exe";
        let io = std::io::Error::other(format!("failed to unpack `{name}`"));
        for e in [LyraError::Io(io), LyraError::UnsafeEntry(name.into())] {
            let text = error_text(&e);
            assert!(text.contains("goodgpj.exe"), "{text:?}");
        }
    }
}
