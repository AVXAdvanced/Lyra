//! Slint frontend. All state lives here; the `.slint` files only render it.

mod settings;
#[cfg(debug_assertions)]
mod tour;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use lyra::{EXTENSION, EncryptOptions, LyraError, SecretString};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use settings::Settings;

slint::include_modules!();

/// Keeps the "working" screen up long enough for its animation to read,
/// even when sealing a tiny file is near-instant.
const MIN_WORK_TIME: Duration = Duration::from_millis(1200);

struct Entry {
    id: i32,
    path: PathBuf,
    is_dir: bool,
    /// `None` while a folder's size is still being computed.
    size: Option<u64>,
}

#[derive(Default)]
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
}

struct App {
    ui: slint::Weak<AppWindow>,
    model: Rc<VecModel<StagedItem>>,
    state: RefCell<State>,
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
    Sealed { output: PathBuf, items: usize },
    Opened { dest: PathBuf, files: u64 },
    Failed(LyraError),
}

pub fn run() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let model = Rc::new(VecModel::<StagedItem>::default());
    ui.set_items(ModelRc::from(model.clone()));

    let settings = Settings::load();
    ui.set_reduce_motion(settings.reduce_motion);
    ui.set_reveal_after(settings.reveal_after);
    ui.set_save_on_desktop(settings.save_on_desktop);

    let app = Rc::new(App {
        ui: ui.as_weak(),
        model,
        state: RefCell::new(State { settings, ..Default::default() }),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.refresh();

    ui.on_browse(|| {
        if let Some(paths) = rfd::FileDialog::new().set_title("Choose files to stage").pick_files() {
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
    ui.on_dismiss(|| with_app(|app| app.dismiss()));
    ui.on_settings_changed(|| with_app(|app| app.save_settings()));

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
        !ui.get_sheet_open() && ui.get_phase() != Phase::Working
    }

    fn set_drag_over(&self, over: bool) {
        self.ui().set_drag_over(over && self.accepting_files());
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
        let size = total.map_or_else(|| "measuring…".to_string(), human_bytes);
        ui.set_summary(format!("{} · {}", plural(n, "item", "items"), size).into());

        let label = if decrypt {
            format!("Open {}", file_name(&st.entries[0].path))
        } else {
            format!("Encrypt {}", describe_counts(&st.entries))
        };
        ui.set_action_label(label.into());
    }

    fn open_sheet(&self) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        let Some(first) = st.entries.first() else { return };

        if is_decrypt_mode(&st.entries) {
            let name = file_name(&first.path);
            st.target_dir = parent_of(&first.path);
            ui.set_sheet_heading(format!("Open {name}").into());
            ui.set_sheet_note("Enter the password this package was sealed with. Its contents go into a new folder; nothing is overwritten.".into());
            ui.set_sheet_action("Decrypt".into());
        } else {
            st.target_dir = if st.settings.save_on_desktop {
                dirs::desktop_dir().unwrap_or_else(|| parent_of(&first.path))
            } else {
                parent_of(&first.path)
            };
            let name = unique_stem(&st.target_dir, &default_package_name(&st.entries));
            ui.set_pkg_name(name.into());
            ui.set_sheet_heading(format!("Seal {}", describe_counts(&st.entries).to_lowercase()).into());
            ui.set_sheet_note("Everything goes into one encrypted .lyra file. Without the password it can't be opened, and there is no recovery.".into());
            ui.set_sheet_action(ui.get_action_label());
        }

        ui.set_folder(display_path(&st.target_dir).into());
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        ui.set_sheet_error(SharedString::new());
        ui.set_reveal(st.settings.reveal_after);
        ui.set_sheet_open(true);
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
        let fail = |msg: &str| ui.set_sheet_error(msg.into());

        let password = ui.get_password();
        if password.is_empty() {
            return fail("Enter a password.");
        }

        let st = self.state.borrow();
        let decrypt = is_decrypt_mode(&st.entries);
        let target_dir = st.target_dir.clone();
        let inputs: Vec<PathBuf> = st.entries.iter().map(|e| e.path.clone()).collect();
        drop(st);

        let job = if decrypt {
            let package = inputs[0].clone();
            let stem = package.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let dest = target_dir.join(unique_stem(&target_dir, &stem));
            ui.set_work_caption(format!("opening {}", file_name(&package)).into());
            Job::Decrypt { package, dest }
        } else {
            if password != ui.get_confirm() {
                return fail("The passwords don't match.");
            }
            let raw = ui.get_pkg_name();
            let name = raw.trim().trim_end_matches(".lyra").trim();
            if name.is_empty() {
                return fail("Give the package a name.");
            }
            if name.contains(['/', '\\']) || name.starts_with('.') {
                return fail("Names can't contain slashes or start with a dot.");
            }
            let output = target_dir.join(format!("{name}.{EXTENSION}"));
            if output.exists() {
                return fail(&format!("{name}.{EXTENSION} already exists in that folder."));
            }
            ui.set_work_caption(format!("sealing {}", describe_counts_paths(&inputs).to_lowercase()).into());
            Job::Encrypt { inputs, output }
        };

        let reveal = ui.get_reveal();
        let pass = SecretString::from(password.to_string());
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

            let outcome = job.run(pass, &mut on_progress);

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
        match outcome {
            Outcome::Sealed { output, items } => {
                let size = fs::metadata(&output).map(|m| human_bytes(m.len())).unwrap_or_default();
                ui.set_result_title("Sealed.".into());
                ui.set_result_detail(
                    format!(
                        "{} · {} · {} inside\n{}",
                        file_name(&output),
                        size,
                        plural(items, "item", "items"),
                        display_path(&parent_of(&output))
                    )
                    .into(),
                );
                if reveal {
                    reveal_in_file_manager(&output);
                }
                st.clear_on_dismiss = true;
                ui.set_phase(Phase::Success);
                ui.invoke_pluck(1.5);
            }
            Outcome::Opened { dest, files } => {
                ui.set_result_title("Opened.".into());
                ui.set_result_detail(
                    format!("{} restored into\n{}", plural(files as usize, "file", "files"), display_path(&dest)).into(),
                );
                if reveal {
                    reveal_in_file_manager(&dest);
                }
                st.clear_on_dismiss = true;
                ui.set_phase(Phase::Success);
                ui.invoke_pluck(1.5);
            }
            Outcome::Failed(e) => {
                let title = match e {
                    LyraError::WrongPassphrase => "Wrong password.",
                    LyraError::Corrupted => "It's damaged.",
                    LyraError::NotAPackage => "Not a Lyra package.",
                    _ => "That didn't work.",
                };
                let detail = match e {
                    LyraError::WrongPassphrase => {
                        "The package wasn't touched. Press OK and try again.".to_string()
                    }
                    other => capitalize(&other.to_string()),
                };
                ui.set_result_title(title.into());
                ui.set_result_detail(detail.into());
                st.clear_on_dismiss = false;
                ui.set_phase(Phase::Failure);
            }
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

    fn save_settings(&self) {
        let ui = self.ui();
        let mut st = self.state.borrow_mut();
        st.settings.reduce_motion = ui.get_reduce_motion();
        st.settings.reveal_after = ui.get_reveal_after();
        st.settings.save_on_desktop = ui.get_save_on_desktop();
        st.settings.save();
    }
}

enum Job {
    Encrypt { inputs: Vec<PathBuf>, output: PathBuf },
    Decrypt { package: PathBuf, dest: PathBuf },
}

impl Job {
    fn run(self, pass: SecretString, progress: &mut dyn FnMut(u64, u64)) -> Outcome {
        match self {
            Job::Encrypt { inputs, output } => {
                let items = inputs.len();
                match lyra::encrypt_paths(&inputs, &output, pass, &EncryptOptions::default(), progress) {
                    Ok(_) => Outcome::Sealed { output, items },
                    Err(e) => Outcome::Failed(e),
                }
            }
            Job::Decrypt { package, dest } => match lyra::decrypt_package(&package, &dest, pass, progress) {
                Ok(r) => Outcome::Opened { dest, files: r.files },
                Err(e) => Outcome::Failed(e),
            },
        }
    }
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
    let tag = if e.is_dir {
        "DIR".to_string()
    } else {
        e.path
            .extension()
            .map(|x| x.to_string_lossy().to_uppercase())
            .filter(|x| !x.is_empty() && x.len() <= 5)
            .unwrap_or_else(|| "FILE".to_string())
    };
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
        (f, 0) => plural(f, "File", "Files"),
        (0, d) => plural(d, "Folder", "Folders"),
        (f, d) => format!("{} + {}", plural(f, "File", "Files"), plural(d, "Folder", "Folders")),
    }
}

fn default_package_name(entries: &[Entry]) -> String {
    match entries {
        [one] if one.is_dir => file_name(&one.path),
        [one] => one.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        many => {
            let parent = parent_of(&many[0].path);
            if many.iter().all(|e| parent_of(&e.path) == parent) {
                parent.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "package".into())
            } else {
                "package".into()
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

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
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
