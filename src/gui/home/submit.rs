//! Going ahead: from checking the form, through the job on its own thread, to
//! saying how it went.

use super::jobs::{Job, Opening, Outcome, Pack, SealedPack, Unlocker};
use super::*;
use crate::gui::quitting::{self, Running, Unfinished};

/// How many files a message lists before "and N more".
const FILES_SHOWN: usize = 200;

/// How many packages a password is tried on at once. Each try derives a key
/// with scrypt, which usually takes between 256 MiB and 1 GiB of memory.
const PASSWORD_TRIES_AT_ONCE: usize = 2;

/// How a job that leaves nothing to do ends on Home: the strings light up the
/// rest of the way, then draw the files together (400 ms, see
/// `ui/strings.slint`) and stay that way for a moment.
const LIGHT_UP: Duration = Duration::from_millis(240);
const GATHER: Duration = Duration::from_millis(480);

/// How long that can be seen before the file manager opens on top of it.
const BEFORE_REVEAL: Duration = Duration::from_millis(1100);

/// How a job went.
#[derive(Default)]
pub(super) struct Ended {
    /// The entries that are done.
    done: Vec<i32>,
    /// What to say about it, and what went wrong.
    text: String,
    problem: Option<Refusal>,
    popup: Option<Popup>,
    /// What it made, or the first of them, for "Show in Finder".
    output: Option<PathBuf>,
    /// Links and special files left out of the packages.
    skipped: Vec<PathBuf>,
}

impl App {
    /// Encrypts or decrypts, as the form says; only that group when `group`
    /// is given.
    pub(in crate::gui) fn submit(&self, group: Option<usize>) {
        let ui = self.ui();
        if ui.get_phase() != Phase::Staged || self.state.borrow().home.checking {
            return;
        }
        // trying changes nothing, so it only says why once more
        if !ui.get_blocked().is_empty() {
            ui.invoke_refused();
            for e in &mut self.state.borrow_mut().home.entries {
                e.told = false;
            }
            return self.tell_blocked();
        }
        self.clear_error();
        let decrypt = self.state.borrow().home.decrypt;
        let started = if decrypt { self.submit_decrypt() } else { self.submit_encrypt(group) };
        if let Err(refusal) = started {
            self.refuse(refusal);
        }
    }

    fn submit_encrypt(&self, group: Option<usize>) -> Result<(), Refusal> {
        let ui = self.ui();
        let with_keys = ui.get_lock_mode() == 1;
        let guard = self.state.borrow();
        let home = &guard.home;
        let (members, _) = home.members();
        if members.is_empty() {
            return Ok(());
        }
        let entries = |items: &[usize]| items.iter().map(|&i| &home.entries[i]).collect::<Vec<&Entry>>();

        let mut packs = Vec::new();
        if members.len() > 1 {
            let mut taken: Vec<String> = Vec::new();
            for (g, items) in members.iter().enumerate().filter(|(g, _)| group.is_none_or(|only| only == *g)) {
                let name = &home.groups[g].name;
                check_name(name).map_err(|e| (Field::General, format!("{name}: {e}")))?;
                let name = free_package_name(&home.target_dir, name, &taken);
                packs.push(Pack::new(&home.target_dir, &name, &entries(items)));
                taken.push(name);
            }
        } else {
            let raw = ui.get_pkg_name();
            let name = raw.trim().trim_end_matches(".lyra").trim();
            check_name(name).map_err(|e| (Field::Name, e))?;
            let pack = Pack::new(&home.target_dir, name, &entries(&members[0]));
            if pack.output.exists() {
                return Err((Field::Name, tr!("{} already exists in that folder.", file_name(&pack.output))));
            }
            packs.push(pack);
        }

        let lock = if with_keys {
            if home.lock_targets.is_empty() {
                return Err((Field::Keys, tr!("Create a key in Keys first, or lock the package with a password.")));
            }
            let keys: Vec<PublicKey> =
                home.lock_targets.iter().filter(|t| t.checked).map(|t| t.public.clone()).collect();
            if keys.is_empty() {
                return Err((Field::Keys, tr!("Select at least one key.")));
            }
            Lock::Keys(keys)
        } else {
            let password = ui.get_password();
            if password.is_empty() {
                return Err((Field::Password, tr!("Enter a password.")));
            }
            if guard.settings.password_too_short(&password) {
                return Err((Field::Password, trn!("Use at least {n} character.", "Use at least {n} characters.", MIN_PASSWORD)));
            }
            if password != ui.get_confirm() {
                return Err((Field::Confirm, tr!("The passwords do not match.")));
            }
            Lock::Password(SecretString::from(password.to_string()))
        };
        drop(guard);

        let caption = match packs.as_slice() {
            [one] => tr!("Encrypting {}", describe_counts(&one.inputs)),
            many => trn!("Creating {n} package", "Creating {n} packages", many.len()),
        };
        let prep = if with_keys { tr!("Locking with your keys") } else { tr!("Deriving key from password") };
        self.start(Job::Encrypt { packs, lock }, caption, prep);
        Ok(())
    }

    fn submit_decrypt(&self) -> Result<(), Refusal> {
        let password = self.ui().get_password();
        let guard = self.state.borrow();
        let locked: Vec<(i32, PathBuf)> = guard
            .home
            .entries
            .iter()
            .filter(|e| matches!(e.package, Some(PackageStatus::Locked)))
            .map(|e| (e.id, e.path.clone()))
            .collect();
        let packages = guard.home.entries.iter().filter(|e| e.package.is_some()).count();
        drop(guard);
        if password.is_empty() || locked.is_empty() {
            return self.decrypt_ready(None);
        }
        let secret = SecretString::from(password.to_string());
        if packages == 1 {
            // decrypting finds out whether it's right, so don't check first
            return self.decrypt_ready(Some(secret));
        }
        self.try_password(secret, locked);
        Ok(())
    }

    /// Tries a password on every package that still needs one, a couple at a
    /// time.
    fn try_password(&self, secret: SecretString, targets: Vec<(i32, PathBuf)>) {
        self.state.borrow_mut().home.checking = true;
        let ui = self.ui();
        ui.set_password(SharedString::new());
        ui.set_checking(true);
        thread::spawn(move || {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let results = std::sync::Mutex::new(Vec::new());
            thread::scope(|scope| {
                for _ in 0..PASSWORD_TRIES_AT_ONCE.min(targets.len()) {
                    scope.spawn(|| {
                        let unlock = Unlock::Password(secret.clone());
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            let Some((id, path)) = targets.get(k) else { break };
                            let r = lyra::check_unlock(path, &unlock);
                            results.lock().unwrap_or_else(|e| e.into_inner()).push((*id, r));
                        }
                    });
                }
            });
            let results = results.into_inner().unwrap_or_else(|e| e.into_inner());
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.password_tried(secret, results)));
        });
    }

    fn password_tried(&self, secret: SecretString, results: Vec<(i32, lyra::Result<()>)>) {
        let mut opened = 0;
        let mut statuses = Vec::new();
        for (id, r) in results {
            match r {
                Ok(()) => {
                    opened += 1;
                    statuses.push((id, PackageStatus::Unlocked(secret.clone())));
                }
                Err(LyraError::WrongPassphrase) => {}
                Err(e) => statuses.push((id, PackageStatus::Bad(error_text(&e)))),
            }
        }
        self.set_statuses(statuses);
        let mut st = self.state.borrow_mut();
        st.home.checking = false;
        let packages = || st.home.entries.iter().filter_map(|e| e.package.as_ref());
        let locked = packages().filter(|s| matches!(s, PackageStatus::Locked)).count();
        let decrypt = st.home.decrypt;
        drop(st);
        self.show_items();
        self.show_form();
        if locked == 0 && opened > 0 && decrypt {
            // that was the last one: go ahead
            if let Err(refusal) = self.decrypt_ready(None) {
                self.refuse(refusal);
            }
            return;
        }
        if locked > 0 {
            self.refuse((
                Field::Password,
                if opened == 0 {
                    tr!("Incorrect password.")
                } else {
                    trn!(
                        "{n} package still requires a password.",
                        "{n} packages still require a password.",
                        locked
                    )
                },
            ));
        }
        self.ui().invoke_focus_form();
        self.tell_blocked();
    }

    /// Decrypts every package that can be opened; `password` is for the only
    /// one staged.
    fn decrypt_ready(&self, password: Option<SecretString>) -> Result<(), Refusal> {
        let guard = self.state.borrow();
        let home = &guard.home;
        let mut taken = Vec::new();
        let mut packages = Vec::new();
        let mut locked = 0;
        for e in &home.entries {
            let unlock = match (&e.package, &password) {
                (Some(PackageStatus::Locked), Some(p)) | (Some(PackageStatus::Unlocked(p)), _) => {
                    Unlocker::Password(p.clone())
                }
                (Some(PackageStatus::Locked), None) => {
                    locked += 1;
                    continue;
                }
                (Some(PackageStatus::KeyUnchecked | PackageStatus::MyKey), _) => match &guard.keys {
                    Ok(ring) => Unlocker::MyKeys(ring.secrets.clone(), ring.key_ids()),
                    Err(e) => return Err((Field::KeyStore, tr!("Your keys are currently unavailable. {}", e))),
                },
                _ => continue,
            };
            let stem = e.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let name = free_folder_name(&home.target_dir, &stem, &taken);
            packages.push(Opening { id: e.id, package: e.path.clone(), dest: home.target_dir.join(&name), unlock });
            taken.push(name);
        }
        drop(guard);
        if packages.is_empty() {
            return Err(if locked > 0 {
                (Field::Password, tr!("Enter a password."))
            } else {
                (Field::General, tr!("None of these packages can be opened."))
            });
        }
        let caption = match packages.as_slice() {
            [one] => tr!("Decrypting {}", file_name(&one.package)),
            many => trn!("Decrypting {n} package", "Decrypting {n} packages", many.len()),
        };
        let with_keys = packages.iter().all(|p| matches!(p.unlock, Unlocker::MyKeys(..)));
        let prep = if with_keys { tr!("Reading your keys") } else { tr!("Deriving key from password") };
        self.start(Job::decrypt(packages), caption, prep);
        Ok(())
    }

    fn start(&self, job: Job, caption: String, prep: String) {
        self.clear_result();
        let ui = self.ui();
        // Don't leave the password sitting in UI properties.
        ui.set_password(SharedString::new());
        ui.set_confirm(SharedString::new());
        ui.set_work_caption(caption.into());
        ui.set_work_prep(prep.into());
        ui.set_progress(0.0);
        let mut st = self.state.borrow_mut();
        let sizes: HashMap<i32, Option<u64>> = st.home.entries.iter().map(|e| (e.id, e.size)).collect();
        st.home.shares = job.shares(|id| sizes.get(&id).copied().flatten());
        drop(st);
        ui.set_phase(Phase::Working);
        self.show_items();

        let weak = self.ui.clone();
        // from here on, so quitting can't miss it
        let running = Running::start();
        thread::spawn(move || {
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut on_progress = move |done: u64, total: u64| {
                let now = Instant::now();
                if now.duration_since(last) < Duration::from_millis(30) && done < total {
                    return;
                }
                last = now;
                let p = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_progress(p.min(1.0)));
            };
            let records = Unfinished::folder().filter(|_| !tour_active());
            let outcome = job.run(&running.cancel, records.as_deref(), &mut on_progress, &mut ask_unmarked);
            drop(running);
            let _ = slint::invoke_from_event_loop(move || with_app(|app| app.finish(outcome)));
        });
    }

    /// The user chose whether to keep the files the warning is about.
    pub(in crate::gui) fn unmarked_answered(&self, keep: bool) {
        self.ui().set_unmarked_open(false);
        if let Some(answer) = self.state.borrow_mut().unmarked_answer.take() {
            let _ = answer.send(keep);
        }
    }

    /// The job is over. If it did something, the strings light up to the end
    /// before Home says how it went, and with nothing left to do they draw the
    /// files together first. That it went wrong is said at once.
    fn finish(&self, outcome: Outcome) {
        let ui = self.ui();
        // there's nothing left to ask about
        ui.set_quit_open(false);
        let ended = self.ended(outcome);
        if ended.done.is_empty() || ui.get_reduce_motion() || ui.get_tab() != 0 {
            return self.settle(ended);
        }
        ui.set_progress(1.0);
        let mut st = self.state.borrow_mut();
        let emptied = st.settings.clear_after && st.home.entries.iter().all(|e| ended.done.contains(&e.id));
        st.home.ending = Some(ended);
        let settle = || with_app(|app| app.settle_now());
        st.home.ending_timer.start(slint::TimerMode::SingleShot, LIGHT_UP, move || {
            if !emptied {
                return settle();
            }
            with_app(|app| {
                app.ui().set_gathering(true);
                app.state.borrow().home.ending_timer.start(slint::TimerMode::SingleShot, GATHER, settle);
            })
        });
    }

    /// Ends what `finish` began: when its time has come, or early because
    /// there are new files.
    pub(super) fn settle_now(&self) {
        let mut st = self.state.borrow_mut();
        st.home.ending_timer.stop();
        let ended = st.home.ending.take();
        drop(st);
        if let Some(ended) = ended {
            self.settle(ended);
        }
    }

    /// What a job did, in words. Packages it made go into the history.
    fn ended(&self, outcome: Outcome) -> Ended {
        let decrypted = matches!(outcome, Outcome::Opened { .. });
        let mut ended = Ended::default();
        let failed = match outcome {
            Outcome::Sealed { done, failed } => {
                let folder = done.first().map(|d| display_path(&parent_of(&d.output))).unwrap_or_default();
                ended.text = match done.as_slice() {
                    [] => tr!("Encryption failed"),
                    [one] => tr!("Saved {0} in {1}", file_name(&one.output), folder),
                    many => trn!("Saved {n} package in {}", "Saved {n} packages in {}", many.len(), folder),
                };
                for d in &done {
                    self.record_package(d);
                }
                ended.skipped = done.iter().flat_map(|d| &d.skipped).map(|p| display_path(p).into()).collect();
                ended.output = done.first().map(|d| d.output.clone());
                ended.done = done.into_iter().flat_map(|d| d.ids).collect();
                failed
            }
            Outcome::Opened { done, failed } => {
                ended.text = match done.as_slice() {
                    [] => tr!("Decryption failed"),
                    [(_, dest, files)] => {
                        trn!("Extracted {n} file to {}", "Extracted {n} files to {}", *files, display_path(dest))
                    }
                    many => trn!(
                        "Extracted {n} package into {}",
                        "Extracted {n} packages into {}",
                        many.len(),
                        display_path(&parent_of(&many[0].1))
                    ),
                };
                ended.output = done.first().map(|(_, dest, _)| dest.clone());
                ended.done = done.into_iter().map(|(id, _, _)| id).collect();
                failed
            }
            Outcome::Problem(detail) => {
                ended.text = tr!("Keys unavailable");
                ended.problem = Some((Field::KeyStore, detail));
                return ended;
            }
        };

        // trying them again needs another key first
        let mut st = self.state.borrow_mut();
        for (path, _) in failed.iter().filter(|(_, e)| matches!(e, LyraError::NoMatchingKey)) {
            if let Some(e) = st.home.entries.iter_mut().find(|e| e.path == *path) {
                e.package = Some(PackageStatus::NoKey(no_key_text()));
                // the pop-up below does
                e.told = true;
            }
        }
        drop(st);

        let nothing_done = ended.done.is_empty();
        let heading = if decrypted { tr!("Decryption failed") } else { tr!("Encryption failed") };
        let by_keys = !failed.is_empty() && failed.iter().all(|(_, e)| matches!(e, LyraError::NoMatchingKey));
        match failed.as_slice() {
            [] => {}
            [(_, LyraError::WrongPassphrase)] if nothing_done => {
                ended.problem = Some((Field::Password, tr!("Incorrect password.")));
            }
            [(_, e)] if nothing_done => {
                let (heading, message) =
                    if by_keys { (tr!("No matching key"), no_key_text()) } else { (heading, error_text(e)) };
                ended.popup = Some(Popup { heading, message, details: String::new(), by_keys });
            }
            many => {
                let lines: Vec<String> =
                    many.iter().map(|(p, e)| format!("{}: {}", file_name(p), error_text(e))).collect();
                let lines = lines.join("\n");
                let text = if decrypted {
                    trn!("{n} could not be opened:\n{}", "{n} could not be opened:\n{}", many.len(), lines)
                } else {
                    trn!("{n} could not be created:\n{}", "{n} could not be created:\n{}", many.len(), lines)
                };
                ended.popup = Some(Popup::with_list(heading, &text, by_keys));
            }
        }
        ended
    }

    /// Says how a job went, and in the form what went wrong. What was done
    /// leaves the list; what wasn't stays for a retry.
    fn settle(&self, ended: Ended) {
        let ui = self.ui();
        let Ended { done, text, output, problem, popup, skipped } = ended;
        let mut st = self.state.borrow_mut();
        let settings = st.settings.clone();
        let shares = std::mem::take(&mut st.home.shares);
        st.home.at_fault = shares.into_keys().filter(|id| !done.contains(id)).collect();
        if !done.is_empty() {
            if settings.clear_after {
                st.home.entries.retain(|e| !done.contains(&e.id));
            }
            // the name just used is taken now
            st.home.name_typed = false;
        }
        st.home.result = output.clone();
        drop(st);

        ui.set_gathering(false);
        ui.set_phase(Phase::Staged);
        self.refresh();
        ui.set_result(text.into());
        ui.set_can_reveal(output.is_some());
        ui.set_failed(done.is_empty());
        if let Some(output) = output {
            ui.invoke_cheer();
            if settings.reveal_after && !tour_active() {
                // it opens in front of Lyra, so not before it's clear how it went
                let wait = if ui.get_reduce_motion() { Duration::ZERO } else { BEFORE_REVEAL };
                slint::Timer::single_shot(wait, move || reveal_in_file_manager(&output));
            }
        }
        if !skipped.is_empty() {
            ui.set_skipped_files(file_list(&skipped).into());
            ui.set_skipped_open(true);
        }
        if let Some(problem) = problem {
            self.refuse(problem);
        }
        if ui.get_phase() == Phase::Staged && ui.get_tab() == 0 {
            ui.invoke_focus_form();
        }
        if let Some(popup) = popup {
            self.pop_up(popup);
        }
        // found while a password was tried, just before this job
        self.tell_blocked();
    }

    fn record_package(&self, made: &SealedPack) {
        let st = self.state.borrow();
        let packed: Vec<&Entry> = st.home.entries.iter().filter(|e| made.ids.contains(&e.id)).collect();
        let items = if st.settings.history_names {
            packed.iter().map(|e| history::Item { name: file_name(&e.path), is_dir: e.is_dir, size: e.size }).collect()
        } else {
            Vec::new()
        };
        let item_count = made.ids.len();
        let days = st.settings.history_days();
        drop(st);

        let package = made.output.clone();
        let (files, bytes) = (made.files, made.bytes);
        let size = fs::metadata(&package).map(|m| m.len()).unwrap_or(0);
        let now = Local::now().timestamp();
        self.edit_history(|s| {
            let id = s.next_id();
            s.add(Record { id, package, created: now, size, item_count, files, bytes, items });
            s.prune(days, now);
            true
        });
    }
}

/// Asks whether to keep extracted files that couldn't be marked as downloaded.
/// Runs on the worker thread and waits for the answer.
pub(in crate::gui) fn ask_unmarked(package: &Path, files: &[PathBuf]) -> bool {
    let message = tr!("{} was downloaded, but the following files could not be marked as coming from the internet. Your system may open these files without the usual warning. Keep these files only if you trust the creator of the package.", file_name(package));
    let list = file_list(files);
    let (answer, answered) = mpsc::channel();
    let _ = slint::invoke_from_event_loop(move || {
        with_app(|app| {
            app.state.borrow_mut().unmarked_answer = Some(answer);
            let ui = app.ui();
            ui.set_unmarked_message(message.into());
            ui.set_unmarked_files(list.into());
            ui.set_unmarked_open(true);
        })
    });
    // nobody answers anymore once Lyra is quitting
    loop {
        match answered.recv_timeout(Duration::from_millis(100)) {
            Err(mpsc::RecvTimeoutError::Timeout) if !quitting::stopping() => {}
            answer => return answer.unwrap_or(false),
        }
    }
}

/// One file per line. The names can come from whoever made the package.
fn file_list(files: &[PathBuf]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .take(FILES_SHOWN)
        .map(|f| f.display().to_string().chars().filter(|&c| lyra::is_safe_name_char(c)).collect())
        .collect();
    if files.len() > FILES_SHOWN {
        lines.push(trn!("and {n} more", "and {n} more", files.len() - FILES_SHOWN));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmarked_files_are_listed_safely() {
        let odd = PathBuf::from("a/good\u{202e}gpj\nb.app");
        assert_eq!(file_list(&[odd, "c".into()]), "a/goodgpjb.app\nc");
        let many = vec![PathBuf::from("x"); FILES_SHOWN + 3];
        assert_eq!(file_list(&many).lines().count(), FILES_SHOWN + 1);
    }
}
