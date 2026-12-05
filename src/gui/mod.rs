//! Slint frontend. All state lives here; the `.slint` files only render it.

mod dev;
mod history;
mod i18n;
mod install;
mod key_screens;
mod keys;
mod notes;
mod settings;
mod updates;
#[cfg(debug_assertions)]
mod tour;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, TimeZone, Weekday};
use lyra::release::Importance;
use lyra::{EXTENSION, EncryptOptions, Lock, LyraError, PackageKind, PublicKey, SecretString, Unlock};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use history::{OpenError, Record, Store};
use i18n::{tr, trc, trn};
use keys::{Keyring, Secrets};
use settings::Settings;
use updates::{AutoCheck, Release};

slint::include_modules!();

/// Keeps the "working" screen up long enough for its animation to read,
/// even when sealing a tiny file is near-instant.
const MIN_WORK_TIME: Duration = Duration::from_millis(1200);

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

struct Entry {
    id: i32,
    path: PathBuf,
    is_dir: bool,
    /// `None` while a folder's size is still being computed.
    size: Option<u64>,
}

struct State {
    entries: Vec<Entry>,
    next_id: i32,
    /// Destination folder chosen in the seal dialog.
    target_dir: PathBuf,
    settings: Settings,
    /// Files dropped in the current drag, collected before staging as a batch.
    pending_drop: Vec<PathBuf>,
    /// After success, OK clears the stage; after failure it keeps it for a retry.
    clear_on_dismiss: bool,
    /// What the Updates page shows for real; the mock never touches this.
    update: UpdateStatus,
    /// The last successful check, as saved on disk.
    update_record: updates::Record,
    /// When the last check failed this session, so automatic ones back off.
    update_failed_at: Option<i64>,
    /// The mock release (Development) has been looked at on the Updates page.
    mock_update_seen: bool,
    /// Set while an update is being installed; setting the flag cancels it.
    install_cancel: Option<Arc<AtomicBool>>,
    /// The reminder about an important update has been shown this session.
    important_warned: bool,
    history: HistoryState,
    history_query: String,
    /// `Err` holds why the key list couldn't be read.
    keys: Result<Keyring, String>,
    /// Who can open the package being encrypted, in the order shown.
    lock_targets: Vec<LockTarget>,
    /// The key dialog that's open, with whatever it needs to finish.
    dialog: Option<key_screens::Dialog>,
    /// What the open "Delete key" / "Remove contact" confirmation is about.
    ask: Option<key_screens::Ask>,
    flash_serial: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 0,
            target_dir: PathBuf::new(),
            settings: Settings::default(),
            pending_drop: Vec::new(),
            clear_on_dismiss: false,
            update: UpdateStatus::default(),
            update_record: updates::Record::default(),
            update_failed_at: None,
            mock_update_seen: false,
            install_cancel: None,
            important_warned: false,
            history: HistoryState::default(),
            history_query: String::new(),
            keys: Err(String::new()),
            lock_targets: Vec::new(),
            dialog: None,
            ask: None,
            flash_serial: 0,
        }
    }
}

struct LockTarget {
    name: String,
    public: PublicKey,
    mine: bool,
    checked: bool,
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
    /// At startup or on opening the Updates page; skipped while fresh.
    Auto,
}

struct App {
    ui: slint::Weak<AppWindow>,
    model: Rc<VecModel<StagedItem>>,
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

enum Outcome {
    Sealed { output: PathBuf, items: usize, files: u64, bytes: u64 },
    Opened { dest: PathBuf, files: u64 },
    Failed(LyraError),
    /// Something outside the package went wrong, e.g. the keychain.
    Problem { title: String, detail: String },
}

pub fn run() -> Result<(), slint::PlatformError> {
    // Started by "Run roundtrip tests": run them before the window opens.
    let roundtrip = dev::requested().then(dev::run_roundtrip);

    // what's left of an update that never finished
    install::clean_up();

    let ui = AppWindow::new()?;
    let model = Rc::new(VecModel::<StagedItem>::default());
    ui.set_items(ModelRc::from(model.clone()));
    let history_model = Rc::new(VecModel::<HistoryEntry>::default());
    ui.set_history(ModelRc::from(history_model.clone()));
    let lock_model = Rc::new(VecModel::<LockChoice>::default());
    ui.set_lock_choices(ModelRc::from(lock_model.clone()));

    let settings = Settings::load();
    // before any text is made, so it all comes out in the right language
    i18n::select(i18n::resolve(&settings.language));
    ui.set_language_follow_system(settings.language.is_empty());
    let theme = ui.global::<Theme>();
    theme.set_serif_covers_language(i18n::serif_covers_current());
    theme.set_fit_text(i18n::current() != i18n::ENGLISH);
    theme.set_mode(settings.theme_mode.clamp(0, 2));
    let accents = theme.get_accents_dark().row_count() as i32;
    theme.set_accent_index(settings.accent.clamp(0, accents - 1));
    ui.set_reduce_motion(settings.reduce_motion);
    ui.set_playable_strings(settings.playable_strings);
    ui.set_clear_after(settings.clear_after);
    ui.set_reveal_after(settings.reveal_after);
    ui.set_save_on_desktop(settings.save_on_desktop);
    ui.set_extract_on_desktop(settings.extract_on_desktop);
    ui.set_min_password(settings.min_password);
    ui.set_update_checks(settings.update_checks);
    ui.set_update_prereleases(settings.update_prereleases);
    ui.set_keep_history(settings.keep_history);
    ui.set_history_names(settings.history_names);
    ui.set_history_keep(settings.history_keep.clamp(0, 2));
    ui.set_reveal_label(reveal_label().into());
    let keep_history = settings.keep_history;
    ui.set_dev_tools(cfg!(debug_assertions));
    ui.set_dev_options(settings.dev_options);
    ui.set_roundtrip_available(dev::roundtrip_available());
    let check_at_startup = AutoCheck::from_index(settings.update_checks) == AutoCheck::AtStartup;
    let mut update_record = updates::Record::load();
    if !settings.update_prereleases {
        update_record.forget_prerelease();
    }
    let update = UpdateStatus::from_record(&update_record);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_config_path(Settings::path().map(|p| display_path(&p)).unwrap_or_default().into());

    let app = Rc::new(App {
        ui: ui.as_weak(),
        model,
        history_model,
        lock_model,
        state: RefCell::new(State { settings, keys: open_keyring(), update, update_record, ..Default::default() }),
        clipboard: RefCell::new(None),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.refresh();
    app.refresh_keys();
    app.show_language();
    key_screens::connect(&ui);
    if keep_history {
        app.open_history();
    } else {
        app.refresh_history();
    }

    ui.on_browse(|| {
        if let Some(paths) = rfd::FileDialog::new().set_title(tr!("Choose files to stage")).pick_files() {
            with_app(|app| app.stage(paths));
        }
    });
    ui.on_remove_item(|index| with_app(|app| app.remove(index as usize)));
    ui.on_clear_all(|| with_app(|app| app.clear()));
    ui.on_open_sheet(|| with_app(|app| app.open_sheet()));
    ui.on_choose_folder(|| with_app(|app| app.choose_folder()));
    ui.on_submit(|| with_app(|app| app.submit()));
    ui.on_cancel_sheet(|| {
        with_app(|app| {
            let ui = app.ui();
            ui.set_password(SharedString::new());
            ui.set_confirm(SharedString::new());
            ui.set_sheet_open(false);
        })
    });
    ui.on_lock_toggled(|i| with_app(|app| app.lock_toggled(i as usize)));
    ui.on_lock_mode_changed(|_| with_app(|app| app.ui().set_sheet_error(SharedString::new())));
    ui.on_dismiss(|| with_app(|app| app.dismiss()));
    ui.on_settings_changed(|| with_app(|app| app.save_settings()));
    ui.on_open_source(|| open_url(updates::REPO_URL));
    ui.on_open_readme(|| open_url(updates::README_URL));
    ui.on_open_translation_readme(|| open_url(updates::TRANSLATIONS_URL));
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
    // only web pages: the notes come from GitHub and are cached on disk
    ui.on_open_note_link(|url| {
        if let Some(url) = notes::safe_url(&url) {
            open_url(url);
        }
    });
    ui.on_open_releases(|| open_url(&updates::releases_url()));
    ui.on_open_installed_release(|| open_url(&updates::installed_release_url()));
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
            app.open_release_page();
        })
    });
    ui.on_mock_update_changed(|| {
        with_app(|app| {
            // a freshly switched-on mock is a new notification, unless it
            // appears on the Updates page itself
            app.state.borrow_mut().mock_update_seen = false;
            if app.updates_page_open() {
                app.mark_update_seen();
            }
            app.show_update_status();
            // what an important update looks like at startup
            let ui = app.ui();
            if ui.get_mock_update() && mock_importance(&ui) == Importance::Important && !ui.get_confirm_open() {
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
    ui.on_history_help(|| open_url(HISTORY_HELP_URL));
    ui.on_language_chosen(|code| with_app(|app| app.set_language(code.to_string())));
    ui.on_language_follow_changed(|| {
        with_app(|app| {
            // Switching "Match the system" off keeps the language in use.
            let setting = if app.ui().get_language_follow_system() { String::new() } else { i18n::current().to_string() };
            app.set_language(setting);
        })
    });
    ui.on_run_roundtrip(|| {
        with_app(|app| app.save_settings());
        match dev::relaunch_for_roundtrip() {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => eprintln!("lyra: couldn't relaunch for the roundtrip tests: {e}"),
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
    app.warn_if_important();
    if check_at_startup {
        app.check_updates(CheckReason::Auto);
    }

    // Slint has no OS-level file drop yet, so listen to winit directly.
    ui.window().on_winit_window_event(|_window, event| {
        match event {
            WindowEvent::HoveredFile(_) => with_app(|app| app.set_drag_over(true)),
            WindowEvent::HoveredFileCancelled => with_app(|app| app.set_drag_over(false)),
            WindowEvent::DroppedFile(path) => with_app(|app| app.queue_drop(path.clone())),
            _ => return EventResult::Propagate,
        }
        EventResult::PreventDefault
    });

    // Kept alive until the window closes.
    let recheck = slint::Timer::default();
    recheck.start(slint::TimerMode::Repeated, updates::RECHECK_EVERY, || {
        with_app(|app| app.periodic_update_check())
    });

    #[cfg(debug_assertions)]
    tour::start_if_requested();

    ui.run()
}

impl App {
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("UI outlives the app state")
    }

    fn accepting_files(&self) -> bool {
        let ui = self.ui();
        !ui.get_sheet_open() && !ui.get_kd_open() && ui.get_phase() != Phase::Working
    }

    fn set_drag_over(&self, over: bool) {
        let ui = self.ui();
        let over = over && self.accepting_files();
        // Files dragged over any page land on Home, so show it.
        if over {
            ui.set_tab(0);
        }
        ui.set_drag_over(over);
    }

    /// winit delivers one `DroppedFile` per file; batch them so a drop of
    /// twenty files is staged (and animated) as one gesture.
    fn queue_drop(&self, path: PathBuf) {
        let mut st = self.state.borrow_mut();
        st.pending_drop.push(path);
        if st.pending_drop.len() == 1 {
            slint::Timer::single_shot(Duration::from_millis(40), || {
                with_app(|app| {
                    let paths = std::mem::take(&mut app.state.borrow_mut().pending_drop);
                    app.ui().set_drag_over(false);
                    app.stage(paths);
                })
            });
        }
    }

    fn stage(&self, paths: Vec<PathBuf>) {
        if !self.accepting_files() {
            return;
        }
        let ui = self.ui();
        ui.set_tab(0);
        if ui.get_phase() == Phase::Success {
            self.clear();
        }

        let mut added = 0;
        {
            let mut st = self.state.borrow_mut();
            for path in paths {
                let path = fs::canonicalize(&path).unwrap_or(path);
                if st.entries.iter().any(|e| e.path == path) {
                    continue;
                }
                let Ok(meta) = fs::metadata(&path) else { continue };
                let id = st.next_id;
                st.next_id += 1;
                let is_dir = meta.is_dir();
                let entry = Entry { id, path, is_dir, size: (!is_dir).then_some(meta.len()) };
                if is_dir {
                    spawn_folder_size(id, entry.path.clone());
                }
                self.model.push(item_for(&entry));
                st.entries.push(entry);
                added += 1;
            }
        }

        if added > 0 {
            ui.invoke_pluck(0.55 + 0.05 * added.min(10) as f32);
            if ui.get_phase() == Phase::Failure {
                ui.set_phase(Phase::Staged);
            }
        }
        self.refresh();
    }

    fn remove(&self, index: usize) {
        let mut st = self.state.borrow_mut();
        if index < st.entries.len() {
            st.entries.remove(index);
            self.model.remove(index);
        }
        drop(st);
        self.refresh();
    }

    fn clear(&self) {
        self.state.borrow_mut().entries.clear();
        self.model.set_vec(Vec::new());
        self.refresh();
    }

    fn folder_sized(&self, id: i32, bytes: u64) {
        let mut st = self.state.borrow_mut();
        if let Some(i) = st.entries.iter().position(|e| e.id == id) {
            st.entries[i].size = Some(bytes);
            self.model.set_row_data(i, item_for(&st.entries[i]));
        }
        drop(st);
        self.refresh();
    }

    /// Recompute everything derived from the staged entries.
    fn refresh(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        let n = st.entries.len();

        if matches!(ui.get_phase(), Phase::Idle | Phase::Staged) {
            ui.set_phase(if n == 0 { Phase::Idle } else { Phase::Staged });
        }

        let decrypt = is_decrypt_mode(&st.entries);
        ui.set_decrypt_mode(decrypt);

        let total: Option<u64> = st.entries.iter().map(|e| e.size).sum();
        let size = total.map_or_else(|| tr!("measuring…"), human_bytes);
        ui.set_summary(trn!("{n} item, {}", "{n} items, {}", n, size).into());

        let label = if decrypt { tr!("Decrypt") } else { trn!("Encrypt {n} item", "Encrypt {n} items", n) };
        ui.set_action_label(label.into());
    }

    fn open_sheet(&self) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        let Some(first) = st.entries.first() else { return };

        if is_decrypt_mode(&st.entries) {
            let name = file_name(&first.path);
            let key_package = lyra::package_kind(&first.path).ok() == Some(PackageKind::Keys);
            st.target_dir = if st.settings.extract_on_desktop {
                dirs::desktop_dir().unwrap_or_else(|| parent_of(&first.path))
            } else {
                parent_of(&first.path)
            };
            ui.set_key_package(key_package);
            ui.set_sheet_heading(tr!("Decrypt {}", name).into());
            ui.set_sheet_note(
                if key_package {
                    tr!("The contents go into a new folder, so nothing is overwritten.")
                } else {
                    tr!("Enter the password used to encrypt this package. The contents go into a new folder, so nothing is overwritten.")
                }
                .into(),
            );
            ui.set_sheet_action(tr!("Decrypt").into());
        } else {
            st.target_dir = if st.settings.save_on_desktop {
                dirs::desktop_dir().unwrap_or_else(|| parent_of(&first.path))
            } else {
                parent_of(&first.path)
            };
            let name = unique_stem(&st.target_dir, &default_package_name(&st.entries));
            ui.set_pkg_name(name.into());
            ui.set_sheet_heading(tr!("Encrypt {}", describe_counts(&st.entries)).into());
            ui.set_sheet_note(
                tr!("All items are packed into one .lyra file. If you lose the password or key, the files can't be recovered.").into(),
            );
            ui.set_sheet_action(tr!("Encrypt").into());
            ui.set_key_package(false);
            st.lock_targets = match &st.keys {
                Ok(ring) => ring
                    .keys
                    .iter()
                    .map(|k| (k.name.clone(), &k.public, true, ring.default.as_deref() == Some(&k.id)))
                    .chain(ring.contacts.iter().map(|c| (c.name.clone(), &c.public, false, false)))
                    .filter_map(|(name, public, mine, checked)| {
                        Some(LockTarget { name, public: public.parse().ok()?, mine, checked })
                    })
                    .collect(),
                Err(_) => Vec::new(),
            };
        }

        ui.set_folder(display_path(&st.target_dir).into());
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        ui.set_sheet_error(SharedString::new());
        ui.set_reveal(st.settings.reveal_after);
        drop(st);
        self.refresh_lock_choices();
        ui.set_sheet_open(true);
    }

    fn lock_toggled(&self, index: usize) {
        if let Some(t) = self.state.borrow_mut().lock_targets.get_mut(index) {
            t.checked = !t.checked;
        }
        self.ui().set_sheet_error(SharedString::new());
        self.refresh_lock_choices();
    }

    fn refresh_lock_choices(&self) {
        let st = self.state.borrow();
        let rows: Vec<LockChoice> = st
            .lock_targets
            .iter()
            .map(|t| LockChoice {
                name: t.name.clone().into(),
                fingerprint: t.public.fingerprint().into(),
                mine: t.mine,
                checked: t.checked,
            })
            .collect();
        let mine = st.lock_targets.iter().filter(|t| t.checked && t.mine).count();
        let others = st.lock_targets.iter().filter(|t| t.checked && !t.mine).count();
        let note = match (mine, others) {
            (0, 0) => String::new(),
            (0, 1) => tr!("Only that person can open it. You won't be able to open it yourself."),
            (0, n) => trn!(
                "Only those {n} people can open it. You won't be able to open it yourself.",
                "Only those {n} people can open it. You won't be able to open it yourself.",
                n
            ),
            (_, 0) => String::new(),
            (_, n) => trn!("You and {n} other person can open it.", "You and {n} other people can open it.", n),
        };
        drop(st);
        self.lock_model.set_vec(rows);
        self.ui().set_lock_note(note.into());
    }

    fn choose_folder(&self) {
        let start = self.state.borrow().target_dir.clone();
        if let Some(dir) = rfd::FileDialog::new().set_directory(&start).pick_folder() {
            self.ui().set_folder(display_path(&dir).into());
            self.state.borrow_mut().target_dir = dir;
        }
    }

    fn submit(&self) {
        let ui = self.ui();
        let fail = |msg: String| ui.set_sheet_error(msg.into());

        let st = self.state.borrow();
        let decrypt = is_decrypt_mode(&st.entries);
        let with_keys = if decrypt { ui.get_key_package() } else { ui.get_lock_mode() == 1 };
        let password = ui.get_password();
        if !with_keys && password.is_empty() {
            return fail(tr!("Enter a password."));
        }
        let target_dir = st.target_dir.clone();
        let inputs: Vec<PathBuf> = st.entries.iter().map(|e| e.path.clone()).collect();
        drop(st);

        let job = if decrypt {
            let package = inputs[0].clone();
            let stem = package.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let dest = target_dir.join(unique_stem(&target_dir, &stem));
            ui.set_work_caption(tr!("Decrypting {}", file_name(&package)).into());
            let unlock = if with_keys {
                match &self.state.borrow().keys {
                    Ok(ring) => Unlocker::MyKeys(ring.secrets.clone(), ring.key_ids()),
                    Err(e) => return fail(tr!("Your keys can't be used right now. {}", e)),
                }
            } else {
                Unlocker::Password(SecretString::from(password.to_string()))
            };
            Job::Decrypt { package, dest, unlock }
        } else {
            let lock = if with_keys {
                let st = self.state.borrow();
                let keys: Vec<PublicKey> =
                    st.lock_targets.iter().filter(|t| t.checked).map(|t| t.public.clone()).collect();
                if st.lock_targets.is_empty() {
                    return fail(tr!("Create a key in Keys first, or lock it with a password."));
                }
                if keys.is_empty() {
                    return fail(tr!("Choose at least one key."));
                }
                Lock::Keys(keys)
            } else {
                let min = self.state.borrow().settings.min_password.max(0) as usize;
                if password.chars().count() < min {
                    return fail(trn!(
                        "Use at least {n} character. You can change the minimum in Settings under General.",
                        "Use at least {n} characters. You can change the minimum in Settings under General.",
                        min
                    ));
                }
                if password != ui.get_confirm() {
                    return fail(tr!("The passwords don't match."));
                }
                Lock::Password(SecretString::from(password.to_string()))
            };
            let raw = ui.get_pkg_name();
            let name = raw.trim().trim_end_matches(".lyra").trim();
            if name.is_empty() {
                return fail(tr!("Give the package a name."));
            }
            if name.contains(['/', '\\']) || name.starts_with('.') {
                return fail(tr!("Names can't contain slashes or start with a dot."));
            }
            let output = target_dir.join(format!("{name}.{EXTENSION}"));
            if output.exists() {
                return fail(tr!("{} already exists in that folder.", format!("{name}.{EXTENSION}")));
            }
            ui.set_work_caption(tr!("Encrypting {}", describe_counts_paths(&inputs)).into());
            Job::Encrypt { inputs, output, lock }
        };

        ui.set_work_prep(
            match (&job, with_keys) {
                (_, false) => tr!("Deriving key from password"),
                (Job::Decrypt { .. }, true) => tr!("Reading your keys"),
                (Job::Encrypt { .. }, true) => tr!("Locking with your keys"),
            }
            .into(),
        );
        let reveal = ui.get_reveal();
        // Don't leave the password sitting in UI properties.
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        ui.set_sheet_open(false);
        ui.set_progress(0.0);
        ui.set_phase(Phase::Working);

        let weak = self.ui.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let progress_ui = weak.clone();
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut on_progress = move |done: u64, total: u64| {
                let now = Instant::now();
                if now.duration_since(last) < Duration::from_millis(30) && done < total {
                    return;
                }
                last = now;
                let p = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                let _ = progress_ui.upgrade_in_event_loop(move |ui| ui.set_progress(p.min(1.0)));
            };

            let outcome = job.run(&mut on_progress);

            let _ = weak.upgrade_in_event_loop(|ui| ui.set_progress(1.0));
            let elapsed = started.elapsed();
            if elapsed < MIN_WORK_TIME {
                thread::sleep(MIN_WORK_TIME - elapsed);
            }
            thread::sleep(Duration::from_millis(250)); // let 100% land
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| app.finish(outcome, reveal));
            });
        });
    }

    fn finish(&self, outcome: Outcome, reveal: bool) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        let mut sealed = None;
        match outcome {
            Outcome::Sealed { output, items, files, bytes } => {
                sealed = Some((output.clone(), files, bytes));
                let size = fs::metadata(&output).map(|m| human_bytes(m.len())).unwrap_or_default();
                ui.set_result_title(tr!("Encrypted").into());
                ui.set_result_detail(
                    trn!(
                        "{0} ({1}, {n} item)\nin {2}",
                        "{0} ({1}, {n} items)\nin {2}",
                        items,
                        file_name(&output),
                        size,
                        display_path(&parent_of(&output))
                    )
                    .into(),
                );
                if reveal {
                    reveal_in_file_manager(&output);
                }
                st.clear_on_dismiss = st.settings.clear_after;
                ui.set_phase(Phase::Success);
                ui.invoke_pluck(1.5);
            }
            Outcome::Opened { dest, files } => {
                ui.set_result_title(tr!("Decrypted").into());
                ui.set_result_detail(
                    trn!("{n} file extracted to\n{}", "{n} files extracted to\n{}", files, display_path(&dest)).into(),
                );
                if reveal {
                    reveal_in_file_manager(&dest);
                }
                st.clear_on_dismiss = st.settings.clear_after;
                ui.set_phase(Phase::Success);
                ui.invoke_pluck(1.5);
            }
            Outcome::Failed(e) => {
                let title = match e {
                    LyraError::WrongPassphrase => tr!("Wrong password"),
                    LyraError::NoMatchingKey => tr!("No matching key"),
                    LyraError::Corrupted => tr!("This package is damaged"),
                    LyraError::NotAPackage => tr!("Not a Lyra package"),
                    _ => tr!("Couldn't finish"),
                };
                let detail = match e {
                    LyraError::WrongPassphrase => tr!("The package is unchanged. Try again with the right password."),
                    LyraError::NoMatchingKey => tr!("None of the keys on this computer can open it. If it was locked to a key from another computer, import that key from the Transfer page in Keys."),
                    other => error_text(&other),
                };
                ui.set_result_title(title.into());
                ui.set_result_detail(detail.into());
                st.clear_on_dismiss = false;
                ui.set_phase(Phase::Failure);
            }
            Outcome::Problem { title, detail } => {
                ui.set_result_title(title.into());
                ui.set_result_detail(detail.into());
                st.clear_on_dismiss = false;
                ui.set_phase(Phase::Failure);
            }
        }
        drop(st);
        if let Some((output, files, bytes)) = sealed {
            self.record_package(output, files, bytes);
        }
    }

    fn dismiss(&self) {
        let clear = std::mem::take(&mut self.state.borrow_mut().clear_on_dismiss);
        let ui = self.ui();
        ui.set_phase(Phase::Staged);
        if clear {
            self.clear();
        } else {
            self.refresh();
        }
    }

    /// Looks for a newer release in the background. Automatic checks only
    /// go out when the saved result is stale (see `updates::Record`); asking
    /// always does, unless a check is already running.
    fn check_updates(&self, reason: CheckReason) {
        let now = Local::now().timestamp();
        {
            let mut st = self.state.borrow_mut();
            if matches!(st.update, UpdateStatus::Checking) {
                return;
            }
            if reason == CheckReason::Auto && (tour_active() || !st.update_record.is_stale(now, st.update_failed_at)) {
                return;
            }
            st.update = UpdateStatus::Checking;
        }
        self.show_update_status();
        let prereleases = self.ui().get_update_prereleases();
        thread::spawn(move || {
            let result = updates::check(env!("CARGO_PKG_VERSION"), prereleases);
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.update_checked(reason, result)));
        });
    }

    fn update_checked(&self, reason: CheckReason, result: Result<Option<Release>, String>) {
        let now = Local::now().timestamp();
        {
            let mut st = self.state.borrow_mut();
            match result {
                Ok(latest) => {
                    let seen = st.update_record.seen.take();
                    st.update_record = updates::Record { checked_at: now, latest, seen };
                    st.update_record.save();
                    st.update_failed_at = None;
                    st.update = UpdateStatus::from_record(&st.update_record);
                }
                Err(e) => {
                    st.update_failed_at = Some(now);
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
        // found while the Updates page is open: it's being looked at now
        if self.updates_page_open() {
            self.mark_update_seen();
        }
        self.show_update_status();
        self.warn_if_important();
    }

    fn updates_page_open(&self) -> bool {
        let ui = self.ui();
        ui.get_tab() == 3 && ui.get_settings_page() == 3
    }

    /// The release on offer has been looked at, so the badge drops its dot.
    /// Remembered per version, so a newer release brings the dot back.
    fn mark_update_seen(&self) {
        let mock = self.ui().get_mock_update();
        let mut st = self.state.borrow_mut();
        if mock {
            st.mock_update_seen = true;
            return;
        }
        let Some(version) = st.update_record.latest.as_ref().map(|r| r.version.clone()) else { return };
        if st.update_record.seen.as_deref() != Some(version.as_str()) {
            st.update_record.seen = Some(version);
            st.update_record.save();
        }
    }

    /// Runs every `updates::RECHECK_EVERY` while Lyra is open. With checks at
    /// startup allowed, a Lyra left open for days still hears about new
    /// releases; `check_updates` only asks GitHub when the result is stale.
    fn periodic_update_check(&self) {
        if AutoCheck::from_index(self.ui().get_update_checks()) == AutoCheck::AtStartup {
            self.check_updates(CheckReason::Auto);
        }
    }

    /// The Updates page was opened: refresh "last checked", and look again
    /// if the user allows it and the last result is stale.
    fn updates_shown(&self) {
        self.mark_update_seen();
        self.show_update_status();
        if AutoCheck::from_index(self.ui().get_update_checks()) != AutoCheck::Off {
            self.check_updates(CheckReason::Auto);
        }
    }

    /// Pushes the update status to the UI. With the mock switch on, a fake
    /// release is shown instead, without forgetting the real result.
    fn show_update_status(&self) {
        let ui = self.ui();
        let mock = ui.get_mock_update().then(|| updates::mock(mock_importance(&ui)));
        let st = self.state.borrow();
        let status = match &mock {
            Some(r) => UpdateStatus::Available(r.clone()),
            None => st.update.clone(),
        };
        let (state, release, error) = match status {
            UpdateStatus::NotChecked => (0, None, String::new()),
            UpdateStatus::Checking => (1, None, String::new()),
            UpdateStatus::UpToDate => (2, None, String::new()),
            UpdateStatus::Available(r) => (3, Some(r), String::new()),
            UpdateStatus::Failed(e) => (4, None, e),
        };
        // The badge follows what's known, not the page: it stays up while a
        // new check runs, and the mock shows it too.
        let available = mock.clone().or_else(|| st.update_record.latest.clone());
        let unseen = match &available {
            None => false,
            Some(_) if mock.is_some() => !st.mock_update_seen,
            Some(r) => st.update_record.seen.as_deref() != Some(r.version.as_str()),
        };
        ui.set_update_available(available.is_some());
        ui.set_update_unseen(unseen);
        ui.set_update_important(available.as_ref().is_some_and(|r| r.importance == Importance::Important));
        ui.set_available_version(available.map(|r| r.version).unwrap_or_default().into());
        let last = match st.update_record.checked_at {
            _ if state == 1 => tr!("checking now…"),
            0 => tr!("never"),
            at => last_checked_text(at, Local::now()),
        };
        drop(st);
        ui.set_update_state(state);
        ui.set_update_version(release.as_ref().map(|r| r.version.clone()).unwrap_or_default().into());
        ui.set_update_date(release.as_ref().map(|r| r.date.clone()).unwrap_or_default().into());
        ui.set_update_prerelease(release.as_ref().is_some_and(|r| r.prerelease));
        let notes = release.as_ref().map(|r| notes::blocks(&r.notes)).unwrap_or_default();
        ui.set_update_notes(ModelRc::new(VecModel::from(notes)));
        ui.set_update_importance(match release.as_ref().map(|r| r.importance) {
            Some(Importance::Important) => 1,
            Some(Importance::Manual) => 2,
            _ => 0,
        });
        ui.set_update_installable(release.is_some_and(|r| r.installable() && (mock.is_some() || install::supported())));
        ui.set_update_error(error.into());
        ui.set_last_checked(last.into());
    }

    /// The release on offer: the real one, or the mock.
    fn offered_release(&self) -> Option<Release> {
        let ui = self.ui();
        if ui.get_mock_update() {
            return Some(updates::mock(mock_importance(&ui)));
        }
        match &self.state.borrow().update {
            UpdateStatus::Available(r) => Some(r.clone()),
            _ => None,
        }
    }

    fn open_release_page(&self) {
        let Some(r) = self.offered_release() else { return };
        // also checked here: the cached copy on disk could have been edited
        open_url(&updates::trusted_release_url(&r.url));
    }

    /// Update: installs the release from inside Lyra when it can, otherwise
    /// opens its page to download it by hand, as for manual releases.
    fn download_update(&self) {
        let ui = self.ui();
        let mock = ui.get_mock_update();
        let Some(release) = self.offered_release() else { return };
        if !(release.installable() && (mock || install::supported())) {
            self.open_release_page();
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
            self.install_failed(tr!("Lyra is busy encrypting or decrypting. Try again when it's done."), false);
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
            install::Step::Preparing => (0, tr!("Checking the release signature…")),
            install::Step::Downloading { done, total } => {
                ui.set_install_progress(if total == 0 { 0.0 } else { done as f32 / total as f32 });
                (1, tr!("{0} of {1}", human_bytes(done), human_bytes(total)))
            }
            install::Step::Verifying => (2, tr!("Checking the download…")),
            install::Step::Installing => (3, tr!("Replacing the old version…")),
        };
        ui.set_install_step(index);
        ui.set_install_detail(detail.into());
    }

    fn install_finished(&self, result: Result<PathBuf, install::Error>) {
        match result {
            Ok(bundle) => {
                let ui = self.ui();
                ui.set_install_step(4);
                ui.set_install_detail(tr!("Lyra will open again in a moment.").into());
                self.save_settings();
                if let Err(e) = install::relaunch(&bundle) {
                    eprintln!("lyra: couldn't relaunch after updating: {e}");
                    self.install_failed(tr!("Lyra was updated. Quit and open it again to start the new version."), false);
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
            Err(install::Error::NotWritable) => self.install_failed(
                tr!("Lyra can't replace itself in the folder it's installed in. Download the update and install it by hand."),
                true,
            ),
            Err(install::Error::Failed(e)) => self.install_failed(e, true),
        }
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

    /// Once per session, and so each time Lyra starts: a reminder that an
    /// important update is waiting.
    fn warn_if_important(&self) {
        let ui = self.ui();
        let important = !ui.get_mock_update()
            && self.state.borrow().update_record.latest.as_ref().is_some_and(|r| r.importance == Importance::Important);
        if !important || tour_active() || ui.get_confirm_open() || self.state.borrow().important_warned {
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
        st.settings.reduce_motion = ui.get_reduce_motion();
        st.settings.playable_strings = ui.get_playable_strings();
        st.settings.clear_after = ui.get_clear_after();
        st.settings.reveal_after = ui.get_reveal_after();
        st.settings.save_on_desktop = ui.get_save_on_desktop();
        st.settings.extract_on_desktop = ui.get_extract_on_desktop();
        st.settings.min_password = ui.get_min_password();
        st.settings.update_checks = ui.get_update_checks();
        st.settings.update_prereleases = ui.get_update_prereleases();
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
        theme.set_fit_text(i18n::current() != i18n::ENGLISH);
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
                note: tr!("{}% translated", i18n::progress(code)).into(),
            })
            .collect();
        let system_note = match (i18n::system_language(), sys_locale::get_locale()) {
            (Some(code), _) => tr!("Your system's language is {}.", i18n::name_of(code)),
            (None, Some(locale)) => tr!("Lyra isn't available in your system's language ({}), so English is used.", locale),
            (None, None) => tr!("Your system's language couldn't be found, so English is used."),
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
        {
            let st = self.state.borrow();
            self.model.set_vec(st.entries.iter().map(item_for).collect::<Vec<_>>());
        }
        self.refresh();
        self.refresh_lock_choices();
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

    fn record_package(&self, package: PathBuf, files: u64, bytes: u64) {
        let st = self.state.borrow();
        let items: Vec<history::Item> = if st.settings.history_names {
            st.entries
                .iter()
                .map(|e| history::Item { name: file_name(&e.path), is_dir: e.is_dir, size: e.size })
                .collect()
        } else {
            Vec::new()
        };
        let item_count = st.entries.len();
        let days = st.settings.history_days();
        drop(st);

        let size = fs::metadata(&package).map(|m| m.len()).unwrap_or(0);
        let now = Local::now().timestamp();
        self.edit_history(|s| {
            let id = s.next_id();
            s.add(Record { id, package, created: now, size, item_count, files, bytes, items });
            s.prune(days, now);
            true
        });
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

    /// Stages the package on Home and asks for its password.
    fn history_decrypt(&self, id: u64) {
        let Some(package) = self.history_package(id) else { return };
        if !package.is_file() {
            return self.refresh_history();
        }
        if !self.accepting_files() {
            return;
        }
        let ui = self.ui();
        if matches!(ui.get_phase(), Phase::Success | Phase::Failure) {
            self.state.borrow_mut().clear_on_dismiss = false;
            ui.set_phase(Phase::Staged);
        }
        self.clear();
        self.stage(vec![package]);
        self.open_sheet();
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

enum Job {
    Encrypt { inputs: Vec<PathBuf>, output: PathBuf, lock: Lock },
    Decrypt { package: PathBuf, dest: PathBuf, unlock: Unlocker },
}

/// How a package will be opened. Keys are only read from the keychain on the
/// worker thread, since that can make the system ask for permission.
enum Unlocker {
    Password(SecretString),
    MyKeys(Secrets, Vec<String>),
}

impl Job {
    fn run(self, progress: &mut dyn FnMut(u64, u64)) -> Outcome {
        match self {
            Job::Encrypt { inputs, output, lock } => {
                let items = inputs.len();
                match lyra::encrypt_paths_with(&inputs, &output, lock, &EncryptOptions::default(), progress) {
                    Ok(r) => Outcome::Sealed { output, items, files: r.files, bytes: r.bytes },
                    Err(e) => Outcome::Failed(e),
                }
            }
            Job::Decrypt { package, dest, unlock } => {
                let unlock = match unlock {
                    Unlocker::Password(p) => Unlock::Password(p),
                    Unlocker::MyKeys(secrets, ids) => match secrets.get_all(&ids) {
                        Ok(keys) => Unlock::Keys(keys),
                        Err(detail) => return Outcome::Problem { title: tr!("Keys unavailable"), detail },
                    },
                };
                match lyra::decrypt_package_with(&package, &dest, unlock, progress) {
                    Ok(r) => Outcome::Opened { dest, files: r.files },
                    Err(e) => Outcome::Failed(e),
                }
            }
        }
    }
}

/// Reads the key list. The debug tour uses its own, with keys kept in memory.
fn open_keyring() -> Result<Keyring, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = tour::keys_path() {
        return Keyring::open(path, Secrets::memory());
    }
    let path = Keyring::default_path()
        .ok_or_else(|| tr!("This system doesn't give Lyra a folder to keep its key list in."))?;
    Keyring::open(path, Secrets::System)
}

fn spawn_folder_size(id: i32, path: PathBuf) {
    thread::spawn(move || {
        let bytes = walkdir::WalkDir::new(&path)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        let _ = slint::invoke_from_event_loop(move || with_app(|app| app.folder_sized(id, bytes)));
    });
}

fn item_for(e: &Entry) -> StagedItem {
    let tag = type_tag(&e.path, e.is_dir);
    StagedItem {
        id: e.id,
        name: file_name(&e.path).into(),
        tag: tag.into(),
        is_dir: e.is_dir,
        size: e.size.map_or_else(|| "…".to_string(), human_bytes).into(),
        // golden-ratio sequence: well spread, stable per item
        seed: (e.id as f32 * 0.618_034).fract(),
    }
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

/// One `.lyra` file on its own means "open it"; anything else gets sealed.
fn is_decrypt_mode(entries: &[Entry]) -> bool {
    matches!(entries, [only] if !only.is_dir
        && only.path.extension().is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION)))
}

fn describe_counts(entries: &[Entry]) -> String {
    let dirs = entries.iter().filter(|e| e.is_dir).count();
    counts_text(entries.len() - dirs, dirs)
}

fn describe_counts_paths(paths: &[PathBuf]) -> String {
    let dirs = paths.iter().filter(|p| p.is_dir()).count();
    counts_text(paths.len() - dirs, dirs)
}

fn counts_text(files: usize, dirs: usize) -> String {
    match (files, dirs) {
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

fn default_package_name(entries: &[Entry]) -> String {
    match entries {
        [one] if one.is_dir => file_name(&one.path),
        [one] => one.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        many => {
            let parent = parent_of(&many[0].path);
            if many.iter().all(|e| parent_of(&e.path) == parent) {
                parent.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tr!("package"))
            } else {
                tr!("package")
            }
        }
    }
}

/// `name`, or `name 2`, `name 3`... whichever has no `.lyra` file or folder yet.
fn unique_stem(dir: &Path, name: &str) -> String {
    let taken = |n: &str| dir.join(n).exists() || dir.join(format!("{n}.{EXTENSION}")).exists();
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).expect("unbounded")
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

/// A sentence for the user about what went wrong.
fn error_text(e: &LyraError) -> String {
    match e {
        LyraError::NoInputs => tr!("There's nothing to encrypt."),
        LyraError::InputNotFound(p) => tr!("{} can't be found.", display_path(p)),
        LyraError::DuplicateName(name) => {
            tr!("Two items are both named \u{201c}{}\u{201d}. Rename one, or put them in a folder.", name)
        }
        LyraError::InputChanged(p) => tr!("{} changed while it was being encrypted. Try again.", display_path(p)),
        LyraError::OutputExists(p) => tr!("{} already exists.", display_path(p)),
        LyraError::EmptyPassphrase => tr!("The password can't be empty."),
        LyraError::NotAPackage => tr!("This isn't a Lyra package."),
        LyraError::UnsupportedVersion(v) => {
            tr!("This package uses format version {}, which this version of Lyra can't open.", v)
        }
        LyraError::WrongPassphrase => tr!("Wrong password."),
        LyraError::Corrupted => tr!("The package is damaged or has been tampered with."),
        LyraError::UnsafeEntry(entry) => {
            // the name comes from whoever made the package
            let entry: String = entry.chars().filter(|&c| lyra::is_safe_name_char(c)).collect();
            tr!("The package contains an unsafe item and was rejected: {}", entry)
        }
        LyraError::NeedsKey => tr!("This package is locked with a key, not a password."),
        LyraError::NeedsPassword => tr!("This package is locked with a password, not a key."),
        LyraError::NoMatchingKey => tr!("None of your keys can open this package."),
        LyraError::NoRecipients => tr!("Choose at least one key to lock the package with."),
        LyraError::InvalidKey => tr!("This isn't a valid key."),
        LyraError::NotAKeyFile => tr!("This isn't a Lyra key file."),
        LyraError::UnsupportedKeyFile(v) => {
            tr!("This key file uses version {}, which this version of Lyra can't open.", v)
        }
        LyraError::Crypto(detail) => tr!("Encryption error: {}", detail),
        LyraError::Io(err) => tr!("Input/output error: {}", err),
    }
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

fn reveal_in_file_manager(path: &Path) {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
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

fn open_url(url: &str) {
    use std::process::Command;
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    // Not `cmd /C start`: cmd would treat `&`, `|` and `^` in the URL or path
    // (e.g. a user folder named "Tom & Jerry") as commands.
    #[cfg(target_os = "windows")]
    let _ = Command::new("explorer").arg(url).spawn();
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

/// The importance picked for the mock update (Development).
fn mock_importance(ui: &AppWindow) -> Importance {
    match ui.get_mock_importance() {
        1 => Importance::Important,
        2 => Importance::Manual,
        _ => Importance::Normal,
    }
}

/// The debug tour runs offline: no automatic update checks.
fn tour_active() -> bool {
    cfg!(debug_assertions) && std::env::var_os("LYRA_TOUR").is_some()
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
