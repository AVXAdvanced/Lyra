//! The Keys page and its dialogs: creating, naming, exporting and importing
//! keys, recovery keys, and contacts.
//!
//! Anything that touches the credential store or runs scrypt happens on a
//! worker thread, with the dialog showing "Working…" meanwhile. The index of
//! names and public keys is only ever changed on the UI thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use chrono::Local;
use lyra::keys::{
    KEY_FILE_EXTENSION, PUBLIC_KEY_EXTENSION, export_key, generate_passphrase, import_key, parse_public_key,
    public_key_file,
};
use lyra::{ExposeSecret, KeyBundle, LyraError, PublicKey, SecretKey, SecretString};
use slint::{ModelRc, SharedString, VecModel};

use super::keys::{Existing, Keyring, clean_name, new_id};
use super::i18n::{tr, trn};
use super::{AppWindow, ContactRow, KeyRow, date_text, display_path, file_name, with_app};

/// Key files are tiny; anything much bigger isn't one.
const MAX_KEY_FILE: u64 = 64 * 1024;

/// What the open key dialog is doing. Mirrors `kd-kind` in keys.slint.
pub enum Dialog {
    NewKey,
    RenameKey(String),
    RenameContact(String),
    /// `ids` are the keys offered, in the order shown; `passphrase` is the
    /// generated one, shown until the dialog closes.
    Export { ids: Vec<String>, passphrase: SecretString },
    Import { bytes: Vec<u8>, file: PathBuf },
    ShowRecovery(String),
    EnterRecovery,
    AddContact,
}

impl Dialog {
    fn kind(&self) -> i32 {
        match self {
            Dialog::NewKey => 1,
            Dialog::RenameKey(_) => 2,
            Dialog::RenameContact(_) => 3,
            Dialog::Export { .. } => 4,
            Dialog::Import { .. } => 5,
            Dialog::ShowRecovery(_) => 6,
            Dialog::EnterRecovery => 7,
            Dialog::AddContact => 8,
        }
    }
}

pub enum Ask {
    DeleteKey(String),
    RemoveContact(String),
}

pub fn connect(ui: &AppWindow) {
    ui.on_key_new(|| with_app(|app| app.key_new()));
    ui.on_key_import_file(|| with_app(|app| app.key_import_file()));
    ui.on_key_enter_recovery(|| {
        with_app(|app| {
            app.open_dialog(
                Dialog::EnterRecovery,
                &tr!("Enter a recovery key"),
                &tr!("Enter the recovery key exactly as written down. Spaces and capitalisation are ignored."),
                &tr!("Add key"),
            )
        })
    });
    ui.on_key_export(|| with_app(|app| app.key_export(None)));
    ui.on_contact_add(|| {
        with_app(|app| {
            app.open_dialog(
                Dialog::AddContact,
                &tr!("Add a contact"),
                &tr!("Paste the contact's public key, or open the .lyrapub file you received."),
                &tr!("Add contact"),
            )
        })
    });
    ui.on_key_action(|id, action| with_app(|app| app.key_action(&id, action)));
    ui.on_contact_action(|id, action| with_app(|app| app.contact_action(&id, action)));
    ui.on_kd_submit(|| with_app(|app| app.dialog_submit()));
    ui.on_kd_cancel(|| with_app(|app| app.close_dialog()));
    ui.on_kd_mode_changed(|_| {
        with_app(|app| {
            let ui = app.ui();
            ui.set_kd_error(SharedString::new());
            ui.set_kd_focus(ui.get_kd_focus() + 1);
        })
    });
    ui.on_kd_choice_changed(|_| with_app(|app| app.ui().set_kd_error(SharedString::new())));
    ui.on_kd_key_edited(|text| with_app(|app| app.contact_key_edited(&text)));
    ui.on_kd_open_file(|| with_app(|app| app.contact_open_file()));
    ui.on_ask_confirmed(|| with_app(|app| app.ask_confirmed()));
    ui.on_unmarked_answered(|keep| with_app(|app| app.unmarked_answered(keep)));
}

impl super::App {
    /// Pushes the key list to the Keys page, and to Home.
    pub(super) fn refresh_keys(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        match &st.keys {
            Ok(ring) => {
                let keys: Vec<KeyRow> = ring
                    .keys
                    .iter()
                    .map(|k| KeyRow {
                        id: k.id.clone().into(),
                        name: k.name.clone().into(),
                        fingerprint: fingerprint_of(&k.public).into(),
                        detail: tr!("Created {}", date_text(k.created)).into(),
                        is_default: ring.default.as_deref() == Some(&k.id),
                        backed_up: k.backed_up,
                    })
                    .collect();
                let contacts: Vec<ContactRow> = ring
                    .contacts
                    .iter()
                    .map(|c| ContactRow {
                        id: c.id.clone().into(),
                        name: c.name.clone().into(),
                        fingerprint: fingerprint_of(&c.public).into(),
                        detail: tr!("Added {}", date_text(c.added)).into(),
                    })
                    .collect();
                let default = ring.default_key();
                ui.set_default_key_id(default.map(|k| k.id.clone()).unwrap_or_default().into());
                ui.set_default_key_name(default.map(|k| k.name.clone()).unwrap_or_default().into());
                ui.set_default_key_fingerprint(default.map(|k| fingerprint_of(&k.public)).unwrap_or_default().into());
                ui.set_key_rows(ModelRc::new(VecModel::from(keys)));
                ui.set_contact_rows(ModelRc::new(VecModel::from(contacts)));
                ui.set_keys_state(0);
                ui.set_keys_error(SharedString::new());
            }
            Err(e) => {
                ui.set_key_rows(ModelRc::default());
                ui.set_contact_rows(ModelRc::default());
                ui.set_default_key_id(SharedString::new());
                ui.set_default_key_name(SharedString::new());
                ui.set_default_key_fingerprint(SharedString::new());
                ui.set_keys_state(1);
                ui.set_keys_error(e.clone().into());
            }
        }
        drop(st);
        self.keys_changed();
    }

    /// Runs `f` on the key list and saves it. Shows a notice if saving fails.
    fn edit_keys<T>(&self, f: impl FnOnce(&mut Keyring) -> T) -> Option<T> {
        let mut st = self.state.borrow_mut();
        let ring = st.keys.as_mut().ok()?;
        let out = f(ring);
        let saved = ring.save();
        drop(st);
        self.refresh_keys();
        if let Err(e) = saved {
            self.notice(
                false,
                &tr!("The key list could not be saved"),
                &tr!("This change will be lost when Lyra closes ({}).", e),
            );
        }
        Some(out)
    }

    /// A short message at the bottom of the Keys page.
    fn flash(&self, text: &str) {
        let ui = self.ui();
        ui.set_keys_flash(text.into());
        ui.set_keys_flash_shown(true);
        let serial = {
            let mut st = self.state.borrow_mut();
            st.flash_serial += 1;
            st.flash_serial
        };
        slint::Timer::single_shot(Duration::from_millis(2200), move || {
            with_app(|app| {
                if app.state.borrow().flash_serial == serial {
                    app.ui().set_keys_flash_shown(false);
                }
            })
        });
    }

    /// A one-button message, green for done or red for a problem.
    fn notice(&self, ok: bool, heading: &str, message: &str) {
        let ui = self.ui();
        ui.set_notice_heading(heading.into());
        ui.set_notice_message(message.into());
        ui.set_notice_passed(ok);
        ui.set_confirm_kind(8);
        ui.set_confirm_open(true);
    }

    // ---- the dialog ----

    fn open_dialog(&self, dialog: Dialog, heading: &str, note: &str, action: &str) {
        if self.state.borrow().keys.is_err() {
            return;
        }
        let ui = self.ui();
        ui.set_kd_kind(dialog.kind());
        ui.set_kd_heading(heading.into());
        ui.set_kd_note(note.into());
        ui.set_kd_action(action.into());
        ui.set_kd_name(SharedString::new());
        ui.set_kd_secret(SharedString::new());
        ui.set_kd_confirm(SharedString::new());
        ui.set_kd_shown(SharedString::new());
        ui.set_kd_fingerprint(SharedString::new());
        ui.set_kd_error(SharedString::new());
        ui.set_kd_busy(false);
        ui.set_kd_mode(0);
        ui.set_kd_choices(ModelRc::default());
        ui.set_kd_choice(0);
        self.state.borrow_mut().dialog = Some(dialog);
        ui.set_kd_open(true);
        ui.set_kd_focus(ui.get_kd_focus() + 1);
    }

    /// Closes the dialog and wipes anything secret it was showing or holding.
    fn close_dialog(&self) {
        let ui = self.ui();
        if ui.get_kd_busy() {
            return;
        }
        ui.set_kd_open(false);
        ui.set_kd_secret(SharedString::new());
        ui.set_kd_confirm(SharedString::new());
        ui.set_kd_shown(SharedString::new());
        self.state.borrow_mut().dialog = None;
    }

    fn dialog_error(&self, text: &str) {
        let ui = self.ui();
        ui.set_kd_busy(false);
        ui.set_kd_error(text.into());
    }

    pub(super) fn dialog_submit(&self) {
        let ui = self.ui();
        if ui.get_kd_busy() {
            return;
        }
        ui.set_kd_error(SharedString::new());
        let Some(dialog) = self.state.borrow_mut().dialog.take() else { return };
        // Put it back unless the step below finishes it.
        let keep = match &dialog {
            Dialog::NewKey => self.submit_new_key(),
            Dialog::RenameKey(id) => self.submit_rename(id, true),
            Dialog::RenameContact(id) => self.submit_rename(id, false),
            Dialog::Export { ids, passphrase } => self.submit_export(ids, passphrase),
            Dialog::Import { bytes, file } => self.submit_import(bytes.clone(), file),
            Dialog::ShowRecovery(id) => {
                let id = id.clone();
                self.edit_keys(|r| {
                    if let Some(k) = r.keys.iter_mut().find(|k| k.id == id) {
                        k.backed_up = true;
                    }
                });
                false
            }
            Dialog::EnterRecovery => self.submit_recovery(),
            Dialog::AddContact => self.submit_contact(),
        };
        if keep {
            self.state.borrow_mut().dialog = Some(dialog);
        } else {
            self.close_dialog();
        }
    }

    // ---- creating keys ----

    pub(super) fn key_new(&self) {
        let n = self.state.borrow().keys.as_ref().map_or(0, |r| r.keys.len());
        self.open_dialog(
            Dialog::NewKey,
            &tr!("Create a key"),
            &tr!("Choose a recognisable name, such as the name of the computer the key is for. The name is visible to you and to anyone who receives the public key."),
            &tr!("Create"),
        );
        self.ui().set_kd_name(if n == 0 { tr!("My key") } else { tr!("Key {}", n + 1) }.into());
    }

    /// Returns whether the dialog stays open.
    fn submit_new_key(&self) -> bool {
        let ui = self.ui();
        let name = clean_name(&ui.get_kd_name());
        if name.is_empty() {
            self.dialog_error(&tr!("Enter a key name."));
            return true;
        }
        let Some(secrets) = self.secrets() else { return false };
        ui.set_kd_busy(true);
        thread::spawn(move || {
            let key = SecretKey::generate();
            let id = new_id();
            let stored = secrets.put(&id, &key);
            let public = key.public_key();
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| match stored {
                    Ok(()) => {
                        let now = Local::now().timestamp();
                        app.edit_keys(|r| r.add_key(id.clone(), name.clone(), now, &public, false));
                        app.ui().set_kd_busy(false);
                        app.close_dialog();
                        // A key that only exists here is one lost laptop away
                        // from losing everything locked to it: offer a backup now.
                        app.key_export(Some(id));
                        let ui = app.ui();
                        ui.set_kd_heading(tr!("Back up \u{201c}{}\u{201d}", name).into());
                        ui.set_kd_note(tr!("Your key has been created. Back up the key now to keep access to your packages if this computer is lost. The key can also be backed up later from Your keys.").into());
                    }
                    Err(e) => app.dialog_error(&e),
                })
            });
        });
        true
    }

    // ---- renaming ----

    fn submit_rename(&self, id: &str, is_key: bool) -> bool {
        let name = clean_name(&self.ui().get_kd_name());
        if name.is_empty() {
            self.dialog_error(&tr!("Enter a name."));
            return true;
        }
        self.edit_keys(|r| {
            if is_key {
                if let Some(k) = r.keys.iter_mut().find(|k| k.id == id) {
                    k.name = name;
                }
            } else if let Some(c) = r.contacts.iter_mut().find(|c| c.id == id) {
                c.name = name;
            }
        });
        false
    }

    // ---- exporting ----

    /// Opens the export dialog for `id`, or for the default key with a choice
    /// of all of them.
    fn key_export(&self, id: Option<String>) {
        let (ids, names, choice) = {
            let st = self.state.borrow();
            let Ok(ring) = &st.keys else { return };
            if ring.keys.is_empty() {
                return;
            }
            let ids: Vec<String> = match &id {
                Some(id) => vec![id.clone()],
                None => ring.key_ids(),
            };
            let names: Vec<SharedString> =
                ids.iter().filter_map(|i| ring.key(i)).map(|k| k.name.clone().into()).collect();
            let choice = ring.default.as_ref().and_then(|d| ids.iter().position(|i| i == d)).unwrap_or(0);
            (ids, names, choice)
        };
        let passphrase = generate_passphrase();
        let shown = passphrase.expose_secret().to_string();
        let heading = match names.as_slice() {
            [one] => tr!("Export \u{201c}{}\u{201d}", one),
            _ => tr!("Export a key"),
        };
        self.open_dialog(
            Dialog::Export { ids, passphrase },
            &heading,
            &tr!("The key is saved as a .lyrakey file protected by a passphrase. Import the file on another computer, or keep the file as a backup."),
            &tr!("Save key file…"),
        );
        let ui = self.ui();
        ui.set_kd_shown(shown.into());
        ui.set_kd_choices(ModelRc::new(VecModel::from(names)));
        ui.set_kd_choice(choice as i32);
    }

    fn submit_export(&self, ids: &[String], generated: &SecretString) -> bool {
        let ui = self.ui();
        let own = ui.get_kd_mode() == 1;
        let passphrase = if own {
            let pass = ui.get_kd_secret();
            let min = self.state.borrow().settings.min_password.max(0) as usize;
            if pass.chars().count() < min {
                self.dialog_error(&trn!(
                    "Use at least {n} character. Key files are often copied to other devices, so a strong password is important.",
                    "Use at least {n} characters. Key files are often copied to other devices, so a strong password is important.",
                    min
                ));
                return true;
            }
            if pass != ui.get_kd_confirm() {
                self.dialog_error(&tr!("The passwords do not match."));
                return true;
            }
            SecretString::from(pass.to_string())
        } else {
            SecretString::from(generated.expose_secret().to_string())
        };
        let Some(id) = ids.get(ui.get_kd_choice().max(0) as usize).cloned() else { return false };
        let Some((name, created)) = self.state.borrow().keys.as_ref().ok().and_then(|r| r.key(&id)).map(|k| (k.name.clone(), k.created)) else {
            return false;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Save key file"))
            .set_file_name(format!("{}.{KEY_FILE_EXTENSION}", safe_file_stem(&name)))
            .add_filter(tr!("Lyra key"), &[KEY_FILE_EXTENSION])
            .set_directory(dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_default())
            .save_file()
        else {
            return true;
        };
        let path = with_extension(path, KEY_FILE_EXTENSION);
        let Some(secrets) = self.secrets() else { return false };
        ui.set_kd_busy(true);
        thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let key = secrets
                    .get(&id)?
                    .ok_or_else(|| tr!("This key cannot be exported because it is missing from the keychain."))?;
                let bytes = export_key(&KeyBundle { name, created, key }, passphrase, None)
                    .map_err(|e| super::error_text(&e))?;
                write_atomically(&path, &bytes).map_err(|e| tr!("The file could not be saved ({}).", e))
            })();
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| match result {
                    Ok(()) => {
                        app.edit_keys(|r| {
                            if let Some(k) = r.keys.iter_mut().find(|k| k.id == id) {
                                k.backed_up = true;
                            }
                        });
                        app.ui().set_kd_busy(false);
                        app.close_dialog();
                        let (file, folder) = (file_name(&path), display_path(&super::parent_of(&path)));
                        let message = if own {
                            tr!("{0} in {1} is locked with your password. To use the key on another computer, open Keys, Transfer, Import a key file. Store the file and the password separately.", file, folder)
                        } else {
                            tr!("{0} in {1} is locked with the generated passphrase. To use the key on another computer, open Keys, Transfer, Import a key file. Store the file and the passphrase separately.", file, folder)
                        };
                        app.notice(true, &tr!("Key file saved"), &message);
                    }
                    Err(e) => app.dialog_error(&e),
                })
            });
        });
        true
    }

    // ---- importing ----

    fn key_import_file(&self) {
        if self.state.borrow().keys.is_err() {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Import a key file"))
            .add_filter(tr!("Lyra key"), &[KEY_FILE_EXTENSION])
            .pick_file()
        else {
            return;
        };
        let bytes = match fs::metadata(&path) {
            Ok(m) if m.len() > MAX_KEY_FILE => Err(tr!("The file is too large to be a key file.")),
            Ok(_) => fs::read(&path).map_err(|e| tr!("The file could not be read ({}).", e)),
            Err(e) => Err(tr!("The file could not be read ({}).", e)),
        };
        let bytes = match bytes {
            Ok(b) if b.starts_with(b"LYRK") => b,
            Ok(_) => {
                return self.notice(
                    false,
                    &tr!("Not a key file"),
                    &tr!("{} is not a key file exported from Lyra.", file_name(&path)),
                );
            }
            Err(e) => return self.notice(false, &tr!("The key file could not be opened"), &e),
        };
        let note = tr!("Enter the passphrase or password that was used to save {}.", file_name(&path));
        self.open_dialog(Dialog::Import { bytes, file: path }, &tr!("Import a key"), &note, &tr!("Import"));
    }

    fn submit_import(&self, bytes: Vec<u8>, file: &Path) -> bool {
        let ui = self.ui();
        let pass = ui.get_kd_secret();
        if pass.is_empty() {
            self.dialog_error(&tr!("Enter the passphrase."));
            return true;
        }
        let pass = SecretString::from(pass.to_string());
        let Some(secrets) = self.secrets() else { return false };
        let file = file.to_path_buf();
        ui.set_kd_busy(true);
        thread::spawn(move || {
            let result = import_key(&bytes, pass).map_err(|e| match e {
                LyraError::WrongPassphrase => tr!("This passphrase does not open the key file."),
                LyraError::Corrupted => tr!("The key file is damaged."),
                other => super::error_text(&other),
            });
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| match result {
                    Ok(bundle) => {
                        let name = if clean_name(&bundle.name).is_empty() {
                            file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                        } else {
                            clean_name(&bundle.name)
                        };
                        app.add_secret_key(secrets, bundle.key, name, bundle.created);
                    }
                    Err(e) => app.dialog_error(&e),
                })
            });
        });
        true
    }

    fn submit_recovery(&self) -> bool {
        let ui = self.ui();
        let name = clean_name(&ui.get_kd_name());
        if name.is_empty() {
            self.dialog_error(&tr!("Enter a key name."));
            return true;
        }
        let key = match SecretKey::from_recovery(&ui.get_kd_secret()) {
            Ok(k) => k,
            Err(_) => {
                self.dialog_error(&tr!("This recovery key is not valid. Check for typing errors. Recovery keys start with AGE-SECRET-KEY-PQ-1."));
                return true;
            }
        };
        let Some(secrets) = self.secrets() else { return false };
        ui.set_kd_busy(true);
        self.add_secret_key(secrets, key, name, Local::now().timestamp());
        true
    }

    /// Stores a key that came from a backup, unless it's already here.
    /// Finishes (or fails) the open dialog.
    fn add_secret_key(&self, secrets: super::keys::Secrets, key: SecretKey, name: String, created: i64) {
        let public = key.public_key();
        if let Some(existing) = self.state.borrow().keys.as_ref().ok().and_then(|r| r.existing(&public)) {
            return self.dialog_error(&already_here(existing));
        }
        thread::spawn(move || {
            let id = new_id();
            let stored = secrets.put(&id, &key);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| match stored {
                    Ok(()) => {
                        // It came from a backup, so a backup exists.
                        app.edit_keys(|r| r.add_key(id, name.clone(), created, &public, true));
                        app.ui().set_kd_busy(false);
                        app.close_dialog();
                        app.ui().set_keys_page(0);
                        app.flash(&tr!("Added \u{201c}{}\u{201d}", name));
                    }
                    Err(e) => app.dialog_error(&e),
                })
            });
        });
    }

    // ---- contacts ----

    fn contact_key_edited(&self, text: &str) {
        let fp = parse_public_key(text).map(|(_, k)| k.fingerprint()).unwrap_or_default();
        let ui = self.ui();
        ui.set_kd_fingerprint(fp.into());
        ui.set_kd_error(SharedString::new());
    }

    fn contact_open_file(&self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Open a public key"))
            .add_filter(tr!("Lyra public key"), &[PUBLIC_KEY_EXTENSION])
            .pick_file()
        else {
            return;
        };
        let ui = self.ui();
        let text = match fs::metadata(&path) {
            Ok(m) if m.len() <= MAX_KEY_FILE => fs::read_to_string(&path).ok(),
            _ => None,
        };
        match text.as_deref().map(parse_public_key) {
            Some(Ok((name, key))) => {
                ui.set_kd_secret(key.to_string().into());
                ui.set_kd_fingerprint(key.fingerprint().into());
                ui.set_kd_error(SharedString::new());
                if ui.get_kd_name().trim().is_empty() {
                    let fallback = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.set_kd_name(clean_name(&name.unwrap_or(fallback)).into());
                }
            }
            _ => self.dialog_error(&tr!("{} does not contain a Lyra public key.", file_name(&path))),
        }
    }

    fn submit_contact(&self) -> bool {
        let ui = self.ui();
        let (suggested, key) = match parse_public_key(&ui.get_kd_secret()) {
            Ok(parsed) => parsed,
            Err(_) => {
                self.dialog_error(&tr!("This is not a Lyra public key. Lyra public keys start with age1pq1."));
                return true;
            }
        };
        let mut name = clean_name(&ui.get_kd_name());
        if name.is_empty() {
            name = suggested.map(|n| clean_name(&n)).unwrap_or_default();
        }
        if name.is_empty() {
            self.dialog_error(&tr!("Enter a contact name."));
            return true;
        }
        if let Some(existing) = self.state.borrow().keys.as_ref().ok().and_then(|r| r.existing(&key)) {
            self.dialog_error(&already_here(existing));
            return true;
        }
        let now = Local::now().timestamp();
        self.edit_keys(|r| r.add_contact(name.clone(), now, &key));
        self.ui().set_keys_page(1);
        self.flash(&tr!("Added \u{201c}{}\u{201d}", name));
        false
    }

    // ---- row actions ----

    fn key_action(&self, id: &str, action: i32) {
        let Some(info) = self.state.borrow().keys.as_ref().ok().and_then(|r| r.key(id)).cloned() else { return };
        match action {
            0 => self.copy_public(&info.public),
            1 => self.save_public(&info.name, &info.public),
            2 => self.key_export(Some(info.id)),
            3 => self.show_recovery(info.id, &info.name),
            4 => {
                self.open_dialog(Dialog::RenameKey(info.id), &tr!("Rename key"), "", &tr!("Rename"));
                self.ui().set_kd_name(info.name.into());
            }
            5 => {
                self.edit_keys(|r| r.default = Some(info.id));
                self.flash(&tr!("\u{201c}{}\u{201d} is now your default key", info.name));
            }
            6 => {
                let message = if info.backed_up {
                    tr!("\u{201c}{}\u{201d} will be removed from this computer. Packages locked only with this key cannot be opened here until the key is imported again from your backup.", info.name)
                } else {
                    tr!("\u{201c}{}\u{201d} has never been backed up. Once the key is deleted, packages locked only with this key can never be opened again.", info.name)
                };
                self.ask(Ask::DeleteKey(info.id), 9, &tr!("Delete this key?"), &message);
            }
            _ => {}
        }
    }

    fn contact_action(&self, id: &str, action: i32) {
        let Some(contact) = self.state.borrow().keys.as_ref().ok().and_then(|r| r.contact(id)).cloned() else { return };
        match action {
            0 => self.copy_public(&contact.public),
            1 => self.save_public(&contact.name, &contact.public),
            2 => {
                self.open_dialog(Dialog::RenameContact(contact.id), &tr!("Rename contact"), "", &tr!("Rename"));
                self.ui().set_kd_name(contact.name.into());
            }
            3 => self.ask(
                Ask::RemoveContact(contact.id),
                10,
                &tr!("Remove this contact?"),
                &tr!("You will no longer be able to lock new packages for \u{201c}{}\u{201d}. Packages you have already sent can still be opened by this contact.", contact.name),
            ),
            _ => {}
        }
    }

    fn ask(&self, ask: Ask, kind: i32, heading: &str, message: &str) {
        self.state.borrow_mut().ask = Some(ask);
        let ui = self.ui();
        ui.set_ask_heading(heading.into());
        ui.set_ask_message(message.into());
        ui.set_confirm_kind(kind);
        ui.set_confirm_open(true);
    }

    fn ask_confirmed(&self) {
        let Some(ask) = self.state.borrow_mut().ask.take() else { return };
        match ask {
            Ask::DeleteKey(id) => {
                // Out of the list first: a key left in the keychain is
                // harmless, a listed key without its secret is confusing.
                let removed = self.edit_keys(|r| r.remove_key(&id)).flatten();
                self.ui().set_keys_expanded(SharedString::new());
                let Some(secrets) = self.secrets() else { return };
                if let Some(info) = removed {
                    self.flash(&tr!("Deleted \u{201c}{}\u{201d}", info.name));
                    thread::spawn(move || {
                        if let Err(e) = secrets.delete(&id) {
                            let _ = slint::invoke_from_event_loop(move || {
                                with_app(|app| app.notice(false, &tr!("The key is still in the keychain"), &e))
                            });
                        }
                    });
                }
            }
            Ask::RemoveContact(id) => {
                if self.edit_keys(|r| r.remove_contact(&id)) == Some(true) {
                    self.ui().set_keys_expanded(SharedString::new());
                    self.flash(&tr!("Contact removed"));
                }
            }
        }
    }

    fn show_recovery(&self, id: String, name: &str) {
        let Some(secrets) = self.secrets() else { return };
        let name = name.to_string();
        thread::spawn(move || {
            let result = secrets.get(&id);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|app| match result {
                    Ok(Some(key)) => {
                        app.open_dialog(
                            Dialog::ShowRecovery(id),
                            &tr!("Recovery key for \u{201c}{}\u{201d}", name),
                            &tr!("Use this recovery key to restore the key on any computer. In Keys, open Transfer and select Enter a recovery key."),
                            &tr!("I have written it down"),
                        );
                        app.ui().set_kd_shown(group_recovery(key.to_recovery().expose_secret()).into());
                    }
                    Ok(None) => app.notice(false, &tr!("Key missing"), &tr!("This key is no longer in the keychain.")),
                    Err(e) => app.notice(false, &tr!("The key could not be read"), &e),
                })
            });
        });
    }

    fn copy_public(&self, public: &str) {
        let mut cb = self.clipboard.borrow_mut();
        if cb.is_none() {
            *cb = arboard::Clipboard::new().ok();
        }
        let copied = cb.as_mut().is_some_and(|c| c.set_text(public.to_string()).is_ok());
        drop(cb);
        self.flash(&if copied { tr!("Public key copied") } else { tr!("The clipboard could not be used") });
    }

    fn save_public(&self, name: &str, public: &str) {
        let Ok(key) = public.parse::<PublicKey>() else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr!("Save public key"))
            .set_file_name(format!("{}.{PUBLIC_KEY_EXTENSION}", safe_file_stem(name)))
            .add_filter(tr!("Lyra public key"), &[PUBLIC_KEY_EXTENSION])
            .set_directory(dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_default())
            .save_file()
        else {
            return;
        };
        let path = with_extension(path, PUBLIC_KEY_EXTENSION);
        match write_atomically(&path, public_key_file(name, &key).as_bytes()) {
            Ok(()) => self.flash(&tr!("Saved {}", file_name(&path))),
            Err(e) => self.notice(false, &tr!("The public key could not be saved"), &e.to_string()),
        }
    }

    fn secrets(&self) -> Option<super::keys::Secrets> {
        self.state.borrow().keys.as_ref().ok().map(|r| r.secrets.clone())
    }
}

fn already_here(existing: Existing) -> String {
    match existing {
        Existing::Key(name) => tr!("This key already exists as your key \u{201c}{}\u{201d}.", name),
        Existing::Contact(name) => tr!("This key already exists as your contact \u{201c}{}\u{201d}.", name),
    }
}

fn fingerprint_of(public: &str) -> String {
    public.parse::<PublicKey>().map(|k| k.fingerprint()).unwrap_or_else(|_| tr!("invalid key"))
}

/// `AGE-SECRET-KEY-PQ-1` on its own line, then the rest in groups of four,
/// so it can be copied onto paper and checked back without losing the place.
fn group_recovery(text: &str) -> String {
    match text.split_once("-1") {
        Some((prefix, rest)) if prefix.starts_with("AGE-SECRET-KEY") => {
            let groups: Vec<String> = rest.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
            format!("{prefix}-1\n{}", groups.join(" "))
        }
        _ => text.to_string(),
    }
}

/// A file name from a key or contact name: no path separators or leading dot.
fn safe_file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c })
        .collect();
    let stem = stem.trim().trim_start_matches('.').to_string();
    if stem.is_empty() { tr!("key") } else { stem }
}

fn with_extension(path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) { path } else { path.with_extension(ext) }
}

/// Writes next to the target and renames, so a failure never leaves half a file.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new().prefix(".lyra-").suffix(".tmp").tempfile_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_grouping_reads_back() {
        let key = SecretKey::generate();
        let text = key.to_recovery();
        let grouped = group_recovery(text.expose_secret());
        assert!(grouped.starts_with("AGE-SECRET-KEY-PQ-1\n"));
        assert_eq!(SecretKey::from_recovery(&grouped).unwrap().public_key(), key.public_key());
    }

    #[test]
    fn file_stems_are_safe() {
        assert_eq!(safe_file_stem("../Work: laptop"), "-Work- laptop");
        assert_eq!(safe_file_stem(".hidden"), "hidden");
        assert_eq!(safe_file_stem("  "), "key");
    }
}
