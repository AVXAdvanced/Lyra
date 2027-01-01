//! Debug-only: `LYRA_SHOW=<screen> cargo run` opens Lyra at one screen, menu
//! or message, with sample data, and leaves it open. `LYRA_SHOW=list` prints
//! their names. Nothing is encrypted for the ones that show a job, and like
//! the tour it never touches the real settings, history or keys.
//!
//! Settings > Development has a button for each, which starts a second Lyra
//! that way.
//!
//! With `LYRA_SHOW_SAVE=<file.bmp>` it saves a snapshot and quits instead.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use chrono::Local;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::history::{Item, OpenError, Record};
use super::i18n::{tr, trn};
use super::tour::{Step, finish, make_package, make_samples, passwords, run_steps, save_snapshot, stage};
use super::{AppWindow, DevScreen, DevScreenGroup, Phase, Theme, WebPage, with_app};

/// What a screen is made from.
struct Setup {
    steps: Vec<Step>,
    dir: PathBuf,
    samples: Vec<PathBuf>,
    /// The number after a colon, as in `encrypting:99`.
    percent: Option<f32>,
}

impl Setup {
    fn then(&mut self, delay: u64, step: impl FnOnce(&AppWindow) + 'static) {
        self.steps.push((delay, Box::new(step)));
    }

    fn stage(&mut self, paths: &[PathBuf]) {
        self.steps.push((100, stage(paths)));
    }
}

struct Screen {
    name: &'static str,
    about: &'static str,
    open: fn(&mut Setup),
}

const fn screen(name: &'static str, about: &'static str, open: fn(&mut Setup)) -> Screen {
    Screen { name, about, open }
}

const SCREENS: &[Screen] = &[
    // Home
    screen("home", "Home with nothing on it", |_| {}),
    screen("drop", "files held over the window", |s| s.then(100, |ui| ui.set_drag_over(true))),
    screen("files", "files to encrypt, and the form", |s| s.stage(&s.samples.clone())),
    screen("package", "a package to decrypt", |s| {
        let package = make_package(&s.dir, "letters", &s.samples[..3]);
        s.stage(&[package]);
    }),
    screen("deriving-key", "before the percentage appears", |s| working(s, false, 0.0)),
    screen("encrypting", "the percentage; encrypting:99 for another one", |s| working(s, false, 46.0)),
    screen("decrypting", "the same for a package", |s| working(s, true, 46.0)),
    screen("encrypted", "a job that went well", |s| {
        let folder = super::display_path(&s.dir);
        s.then(100, move |ui| {
            ui.set_result(tr!("Saved {0} in {1}", "samples.lyra", folder).into());
            ui.set_can_reveal(true);
            ui.invoke_cheer();
        });
    }),
    screen("wrong-password", "a job that went wrong", |s| {
        let package = make_package(&s.dir, "letters", &s.samples[..3]);
        s.stage(&[package]);
        s.then(900, |ui| ui.set_password("wrong guess".into()));
        s.then(100, |_| with_app(|app| app.submit(None)));
    }),
    screen("cannot-open", "message: a package nothing here opens", |s| {
        s.then(100, |ui| {
            ui.set_notice_heading(tr!("No matching key").into());
            ui.set_notice_message(tr!("None of your keys can open this package. If it was locked with a key from another computer, import that key under Keys › Transfer.").into());
            ui.set_notice_by_keys(true);
            confirm(ui, 16);
        });
    }),
    screen("skipped", "message: links left out of a package", |s| {
        s.then(100, |ui| {
            ui.set_skipped_files("~/Documents/Project/latest\n~/Documents/Project/tools/python".into());
            ui.set_skipped_open(true);
        });
    }),
    screen("unmarked", "message: files that couldn't be marked", |s| {
        s.then(100, |_| {
            std::thread::spawn(|| {
                let files: Vec<PathBuf> = (1..=12).map(|i| format!("photos/tools/setup {i}.app").into()).collect();
                super::home::ask_unmarked(Path::new("photos.lyra"), &files)
            });
        });
    }),
    screen("quit", "message: closing Lyra during a job", |s| {
        working(s, false, 46.0);
        s.then(600, |ui| ui.set_quit_open(true));
    }),
    // History
    screen("history", "History with a few packages", history),
    screen("history-empty", "History without any", |s| s.then(100, |ui| ui.set_tab(1))),
    screen("history-unavailable", "History that can't be kept", |s| {
        s.then(900, |ui| {
            with_app(|app| {
                app.history_opened(Err(OpenError::NoKeychain {
                    reason: tr!("Lyra was not given access to {}, which stores the key for your history.", super::history::key_store()),
                    detail: "Couldn't access platform secure storage: User interaction is not allowed. (-25308)".into(),
                }))
            });
            ui.set_tab(1);
        });
    }),
    screen("history-unreadable", "History that can't be read", |s| {
        s.then(900, |ui| {
            with_app(|app| app.history_opened(Err(OpenError::Unreadable)));
            ui.set_tab(1);
        });
    }),
    screen("history-clear", "message: clear history", |s| {
        history(s);
        s.then(300, |ui| confirm(ui, 2));
    }),
    screen("history-off", "message: turn history off", |s| settings_message(s, 0, 3)),
    screen("history-start-over", "message: start a new history", |s| {
        s.then(100, |ui| {
            ui.set_tab(1);
            confirm(ui, 4);
        });
    }),
    // Keys
    screen("keys", "your keys", keys),
    screen("keys-empty", "Keys without any", |s| s.then(100, |ui| ui.set_tab(2))),
    screen("contacts", "contacts", |s| {
        keys(s);
        s.then(100, |ui| ui.set_keys_page(1));
    }),
    screen("transfer", "export and import", |s| {
        keys(s);
        s.then(100, |ui| ui.set_keys_page(2));
    }),
    screen("key-new", "dialog: a new key", |s| {
        s.then(100, |ui| ui.set_tab(2));
        s.then(300, |_| with_app(|app| app.key_new()));
    }),
    screen("key-backup", "dialog: back up a new key", |s| {
        s.then(100, |ui| ui.set_tab(2));
        s.then(300, |_| with_app(|app| app.key_new()));
        s.then(100, |ui| ui.invoke_kd_submit());
    }),
    screen("key-rename", "dialog: rename a key", |s| key_action(s, 4)),
    screen("key-export", "dialog: export a key", |s| key_action(s, 2)),
    screen("key-recovery", "dialog: a key's recovery key", |s| key_action(s, 3)),
    screen("key-enter-recovery", "dialog: enter a recovery key", |s| {
        s.then(100, |ui| {
            ui.set_tab(2);
            ui.set_keys_page(2);
        });
        s.then(300, |ui| ui.invoke_key_enter_recovery());
    }),
    screen("key-delete", "message: delete a key", |s| key_action(s, 6)),
    screen("contact-add", "dialog: add a contact", |s| {
        s.then(100, |ui| {
            ui.set_tab(2);
            ui.set_keys_page(1);
        });
        s.then(300, |ui| ui.invoke_contact_add());
    }),
    screen("contact-remove", "message: remove a contact", |s| {
        keys(s);
        s.then(300, |ui| {
            ui.set_keys_page(1);
            if let Some(contact) = ui.get_contact_rows().row_data(0) {
                ui.invoke_contact_action(contact.id, 3);
            }
        });
    }),
    // Settings
    screen("settings", "Settings: General", |s| settings(s, 0)),
    screen("appearance", "Settings: Appearance", |s| settings(s, 1)),
    screen("high-contrast", "the same with the High contrast accent", |s| {
        s.then(100, |ui| ui.global::<Theme>().set_accent_index(1));
        settings(s, 1);
    }),
    screen("custom-accent", "dialog: the custom accent", |s| {
        settings(s, 1);
        s.then(300, |ui| ui.set_accent_picker_open(true));
    }),
    screen("settings-files", "Settings: Files", |s| settings(s, 2)),
    screen("about", "Settings: About", |s| settings(s, 4)),
    screen("development", "Settings: Development", |s| {
        s.then(100, |ui| ui.set_dev_options(true));
        settings(s, 5);
    }),
    screen("screens", "window: the buttons for all of these", |s| {
        s.then(100, |ui| ui.set_dev_options(true));
        settings(s, 5);
        s.then(300, |ui| ui.set_dev_screens_open(true));
    }),
    screen("language", "window: language", |s| {
        settings(s, 0);
        s.then(300, |ui| ui.set_language_options_open(true));
    }),
    screen("version-details", "window: version details", |s| {
        settings(s, 4);
        s.then(300, |ui| ui.set_version_details_open(true));
    }),
    screen("settings-file", "message: open the settings file", |s| settings_message(s, 4, 1)),
    screen("short-passwords", "message: allow short passwords", |s| settings_message(s, 0, 17)),
    screen("development-on", "message: turn on development options", |s| settings_message(s, 0, 5)),
    screen("roundtrip", "message: run the roundtrip tests", |s| settings_message(s, 0, 6)),
    screen("open-github", "message: open GitHub", |s| {
        settings(s, 4);
        s.then(300, |ui| ui.invoke_ask_page(WebPage::License));
    }),
    // Updates
    screen("update", "an update", |s| update(s, 0, 0, 0)),
    screen("update-important", "an important update", |s| update(s, 1, 0, 0)),
    screen("update-manual", "an update to download by hand", |s| update(s, 2, 0, 0)),
    screen("update-blocked", "a release that can't be installed", |s| update(s, -1, 2, 0)),
    screen("update-options", "window: update options", |s| {
        update(s, 0, 0, 0);
        s.then(300, |ui| ui.set_update_options_open(true));
    }),
    screen("update-ask", "message: install an update", |s| update_message(s, 0, 0, 0, 15)),
    screen("update-reminder", "message: an important update is waiting", |s| update_message(s, 1, 0, 0, 11)),
    screen("update-again", "message: install one that failed again", |s| update_message(s, 0, 0, 2, 14)),
    screen("update-incomplete", "message: no update information", |s| update_message(s, -1, 1, 0, 12)),
    screen("update-unsigned", "message: no signature", |s| update_message(s, -1, 2, 0, 12)),
    screen("update-wrong-key", "message: the signature doesn't match", |s| update_message(s, -1, 3, 0, 12)),
    screen("update-other-system", "message: not for this system", |s| update_message(s, -1, 4, 0, 12)),
    screen("update-link", "message: a link in the release notes", |s| {
        update(s, 0, 0, 0);
        s.then(300, |ui| ui.invoke_ask_note_link("https://example.com/a/page?from=lyra".into()));
    }),
    screen("installing", "an update being downloaded; installing:80 for another percentage", |s| {
        let progress = s.percent.unwrap_or(42.0) / 100.0;
        update(s, 0, 0, 0);
        s.then(300, move |ui| {
            ui.set_install_version(ui.get_update_version());
            ui.set_install_step(1);
            ui.set_install_progress(progress);
            ui.set_install_detail(format!("{:.1} MB of 24.0 MB", progress * 24.0).into());
            ui.set_install_open(true);
        });
    }),
    screen("install-failed", "an update that couldn't be installed", |s| {
        update(s, 0, 0, 0);
        s.then(300, |ui| {
            ui.set_install_version(ui.get_update_version());
            ui.set_install_step(5);
            ui.set_install_error(tr!("The download does not match the signed release.").into());
            ui.set_install_fallback(true);
            ui.set_install_open(true);
        });
    }),
];

/// The first screen of each group on the Development page.
const GROUPS: &[(&str, &str)] =
    &[("home", "Home"), ("history", "History"), ("keys", "Keys"), ("settings", "Settings"), ("update", "Updates")];

/// "wrong-password" as a button has it: "Wrong password".
fn label(name: &str) -> String {
    let text = name.replace('-', " ").replace("github", "GitHub");
    text[..1].to_uppercase() + &text[1..]
}

fn groups() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for s in SCREENS {
        if let Some((_, title)) = GROUPS.iter().find(|(first, _)| *first == s.name) {
            groups.push((title, Vec::new()));
        }
        groups.last_mut().expect("the first screen starts a group").1.push(s.name);
    }
    groups
}

thread_local! {
    /// The window opened last from the Development page.
    static OPENED: RefCell<Option<Child>> = const { RefCell::new(None) };
}

/// Opens a screen in a second Lyra, in place of the one before. This one has
/// the real settings, history and keys, so it can't show it itself.
fn open(name: &str) {
    OPENED.with_borrow_mut(|opened| {
        if let Some(mut before) = opened.take() {
            let _ = before.kill();
            let _ = before.wait();
        }
        let started = std::env::current_exe().and_then(|exe| {
            Command::new(exe).env("LYRA_SHOW", name).env_remove("LYRA_SHOW_SAVE").spawn()
        });
        match started {
            Ok(child) => *opened = Some(child),
            Err(e) => eprintln!("lyra: could not open the screen {name}: {e}"),
        }
    });
}

/// The buttons on the Development page.
pub fn connect(ui: &AppWindow) {
    let groups: Vec<DevScreenGroup> = groups()
        .into_iter()
        .map(|(title, names)| {
            let screens: Vec<DevScreen> =
                names.into_iter().map(|name| DevScreen { name: name.into(), label: label(name).into() }).collect();
            DevScreenGroup { title: title.into(), screens: ModelRc::new(VecModel::from(screens)) }
        })
        .collect();
    ui.set_dev_screens(ModelRc::new(VecModel::from(groups)));
    ui.on_open_screen(|name| open(&name));
}

/// A job partway through. It's only pretended, so it stays there.
fn working(s: &mut Setup, decrypt: bool, percent: f32) {
    let progress = s.percent.unwrap_or(percent) / 100.0;
    let caption = if decrypt {
        let package = make_package(&s.dir, "letters", &s.samples[..3]);
        s.stage(&[package]);
        tr!("Decrypting {}", "letters.lyra")
    } else {
        s.stage(&s.samples.clone());
        tr!("Encrypting {}", trn!("{n} file", "{n} files", s.samples.len()))
    };
    s.then(900, passwords);
    s.then(100, move |ui| {
        ui.set_work_prep(tr!("Deriving key from password").into());
        ui.set_work_caption(caption.into());
        ui.set_progress(progress);
        ui.set_phase(Phase::Working);
        with_app(|app| {
            let count = app.list_rows.row_count();
            for i in 0..count {
                let mut row = app.list_rows.row_data(i).expect("a row for each sample");
                (row.from, row.to) = (i as f32 / count as f32, (i + 1) as f32 / count as f32);
                app.list_rows.set_row_data(i, row);
            }
        });
    });
}

fn confirm(ui: &AppWindow, kind: i32) {
    ui.set_confirm_kind(kind);
    ui.set_confirm_open(true);
}

/// Packages that were never made, so they show as missing, and one that's there.
fn history(s: &mut Setup) {
    let there = make_package(&s.dir, "letters", &s.samples[..3]);
    let gone = s.dir.join("Taxes 2026.lyra");
    s.then(900, move |ui| {
        with_app(|app| {
            app.edit_history(|store| {
                for (package, days) in [(gone, 40), (there, 0)] {
                    let items = [("Quarterly report.pdf", false), ("Holiday photos", true)]
                        .map(|(name, is_dir)| Item { name: name.into(), is_dir, size: Some(48_000) });
                    let id = store.next_id();
                    store.add(Record {
                        id,
                        package,
                        created: Local::now().timestamp() - days * 86_400,
                        size: 96_400,
                        item_count: items.len(),
                        files: 5,
                        bytes: 96_000,
                        items: items.into(),
                    });
                }
                true
            })
        });
        ui.set_tab(1);
    });
}

/// A key and a contact.
fn keys(s: &mut Setup) {
    s.then(100, |ui| {
        ui.set_tab(2);
        with_app(|app| app.key_new());
    });
    s.then(100, |ui| ui.invoke_kd_submit());
    // the new key's backup
    s.then(600, |ui| ui.invoke_kd_cancel());
    s.then(100, |ui| {
        ui.invoke_contact_add();
        let key = lyra::SecretKey::generate().public_key().to_string();
        ui.set_kd_name("Ada".into());
        ui.set_kd_secret(key.clone().into());
        ui.invoke_kd_key_edited(key.into());
        ui.invoke_kd_submit();
        ui.set_keys_page(0);
    });
}

/// One of the actions of a key's row (`key_action` in key_screens.rs).
fn key_action(s: &mut Setup, action: i32) {
    keys(s);
    s.then(400, move |ui| ui.invoke_key_action(ui.get_default_key_id(), action));
}

fn settings(s: &mut Setup, page: i32) {
    s.then(100, move |ui| {
        ui.set_settings_page(page);
        ui.set_tab(3);
    });
}

fn settings_message(s: &mut Setup, page: i32, kind: i32) {
    settings(s, page);
    s.then(300, move |ui| confirm(ui, kind));
}

/// The Updates page with a mock release, as on the Development page:
/// its importance (-1 for none), what's wrong with a newer one, and how
/// installing it went before.
fn update(s: &mut Setup, importance: i32, blocked: i32, failure: i32) {
    s.then(100, move |ui| {
        ui.set_mock_update(importance >= 0);
        ui.set_mock_importance(importance.max(0));
        ui.set_mock_blocked(blocked);
        ui.set_mock_failure(failure);
        with_app(|app| app.show_update_status());
    });
    settings(s, 3);
}

fn update_message(s: &mut Setup, importance: i32, blocked: i32, failure: i32, kind: i32) {
    update(s, importance, blocked, failure);
    s.then(300, move |ui| confirm(ui, kind));
}

/// The screen `LYRA_SHOW` asks for, and its number.
fn find(wanted: &str) -> Option<(&'static Screen, Option<f32>)> {
    let (name, percent) = match wanted.split_once(':') {
        Some((name, number)) => (name, Some(number.parse::<f32>().ok().filter(|n| (0.0..=100.0).contains(n))?)),
        None => (wanted, None),
    };
    Some((SCREENS.iter().find(|s| s.name == name)?, percent))
}

/// Before the window opens: lists the screens if `LYRA_SHOW` isn't one.
pub fn check_name() {
    let Some(wanted) = std::env::var_os("LYRA_SHOW") else { return };
    let wanted = wanted.to_string_lossy();
    if find(&wanted).is_some() {
        return;
    }
    let listing = wanted == "list";
    if !listing {
        eprintln!("There is no screen \"{wanted}\". LYRA_SHOW can be:");
    }
    for s in SCREENS {
        println!("  {:<22}{}", s.name, s.about);
    }
    std::process::exit(if listing { 0 } else { 2 });
}

pub fn start_if_requested() {
    let Some(dir) = super::tour::show_folder() else { return };
    let wanted = std::env::var("LYRA_SHOW").unwrap_or_default();
    let Some((screen, percent)) = find(&wanted) else { return };
    let samples = make_samples(&dir).expect("create samples");
    let mut setup = Setup { steps: Vec::new(), dir, samples, percent };
    // the window, its history and its keys are there first
    setup.then(300, |_| {});
    (screen.open)(&mut setup);
    if let Some(path) = std::env::var_os("LYRA_SHOW_SAVE").map(PathBuf::from) {
        setup.then(2500, move |ui| save_snapshot(ui, &path));
        setup.then(100, |_| finish());
    }
    run_steps(setup.steps);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_are_found_by_name() {
        for (i, s) in SCREENS.iter().enumerate() {
            assert!(SCREENS[..i].iter().all(|other| other.name != s.name), "{} is there twice", s.name);
        }
        assert_eq!(groups().len(), GROUPS.len());
        assert_eq!(label("wrong-password"), "Wrong password");
        assert!(matches!(find("encrypting:99"), Some((s, Some(99.0))) if s.name == "encrypting"));
        assert!(matches!(find("encrypting"), Some((_, None))));
        assert!(find("encrypting:x").is_none() && find("encrypting:101").is_none() && find("list").is_none());
    }
}
