//! Debug-only visual tour: `LYRA_TOUR=<dir> cargo run` walks the UI through
//! every state with sample files and saves a snapshot of each to `<dir>`.
//! Lets us review the design without clicking through it by hand.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Model};

use super::i18n::{tr, trn};
use super::{AppWindow, Phase, Theme, WebPage, with_app};

pub type Step = (u64, Box<dyn FnOnce(&AppWindow)>);

/// Where the running tour, whichever it is, keeps its files.
fn folder() -> Option<PathBuf> {
    show_folder()
        .or_else(|| ["LYRA_TOUR", "LYRA_TOUR_HOME", "LYRA_TOUR_GROUPS"].iter().find_map(std::env::var_os).map(PathBuf::from))
}

/// The same for a single screen (show.rs), if one is asked for.
pub fn show_folder() -> Option<PathBuf> {
    std::env::var_os("LYRA_SHOW").map(|_| std::env::temp_dir().join("lyra-show"))
}

/// The tour's throwaway history key: one per run, so reopening works.
pub fn history_key() -> age::pq::Identity {
    static KEY: std::sync::OnceLock<age::pq::Identity> = std::sync::OnceLock::new();
    KEY.get_or_init(age::pq::Identity::generate).clone()
}

/// Where the tour keeps its throwaway history; starts fresh every run.
pub fn history_path() -> Option<PathBuf> {
    let path = folder()?.join("history.age");
    static FRESH: std::sync::Once = std::sync::Once::new();
    FRESH.call_once(|| {
        let _ = fs::remove_file(&path);
    });
    Some(path)
}

/// Where the tour keeps its key list (its secret keys stay in memory).
pub fn keys_path() -> Option<PathBuf> {
    let path = folder()?.join("keys.json");
    static FRESH: std::sync::Once = std::sync::Once::new();
    FRESH.call_once(|| {
        let _ = fs::remove_file(&path);
    });
    Some(path)
}

pub fn start_if_requested() {
    let Some(dir) = std::env::var_os("LYRA_TOUR").map(PathBuf::from) else { return };
    let samples = make_samples(&dir).expect("create tour samples");
    let package = samples[0].parent().unwrap().join("samples.lyra");
    let _ = fs::remove_file(&package);

    let snap = |name: &'static str, dir: &Path| {
        let dir = dir.to_path_buf();
        move |ui: &AppWindow| save_snapshot(ui, &dir.join(format!("{name}.bmp")))
    };

    let s2 = samples.clone();
    let s3 = samples.clone();
    let pkg = package.clone();
    let key_pkg = samples[0].parent().unwrap().join("samples 2.lyra");
    let _ = fs::remove_file(&key_pkg);
    let _ = fs::remove_dir_all(samples[0].parent().unwrap().join("samples 2"));
    let mixed = vec![samples[0].clone(), package.clone(), key_pkg.clone()];
    let steps: Vec<Step> = vec![
        (1200, Box::new(snap("01-idle", &dir))),
        // strings lean towards the pointer and glow around it (the wait lets
        // any pluck on the way in die away)
        (100, Box::new(|ui| move_pointer(ui, Some((300.0, 190.0))))),
        (2200, Box::new(snap("01b-strings-near", &dir))),
        (100, Box::new(|ui| move_pointer(ui, Some((30.0, 205.0))))),
        (2200, Box::new(snap("01c-strings-near-edge", &dir))),
        (100, Box::new(|ui| move_pointer(ui, None))),
        (100, Box::new(|ui| ui.set_drag_over(true))),
        (900, Box::new(snap("02-hover", &dir))),
        (100, Box::new(move |_| with_app(|app| {
            app.ui().set_drag_over(false);
            app.stage(s2);
        }))),
        (350, Box::new(snap("03-dropping", &dir))),
        (1500, Box::new(snap("04-staged", &dir))),
        (100, Box::new(|ui| {
            ui.set_password("correct horse".into());
            ui.set_confirm("correct horse".into());
        })),
        (400, Box::new(snap("05-filled-in", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit(None)))),
        (300, Box::new(snap("06-working", &dir))),
        (3500, Box::new(snap("07-done", &dir))),
        (600, Box::new(move |_| with_app(|app| app.stage(vec![pkg])))),
        (1200, Box::new(snap("08-staged-package", &dir))),
        (100, Box::new(|ui| ui.set_password("wrong guess".into()))),
        (100, Box::new(|_| with_app(|app| app.submit(None)))),
        (4200, Box::new(snap("10-failure", &dir))),
        (100, Box::new(|ui| ui.set_tab(1))),
        (700, Box::new(snap("10b-history", &dir))),
        (100, Box::new(|ui| ui.set_history_expanded(1))),
        (500, Box::new(snap("10c-history-open", &dir))),
        (100, Box::new(|ui| {
            ui.set_history_query("zzz".into());
            ui.invoke_history_search("zzz".into());
        })),
        (400, Box::new(snap("10d-history-no-match", &dir))),
        (100, Box::new(|_| {
            with_app(|app| {
                app.history_opened(Err(super::history::OpenError::NoKeychain {
                    reason: super::i18n::tr!(
                        "Lyra was not given access to {}, which stores the key for your history.",
                        super::history::key_store()
                    ),
                    detail: "Couldn't access platform secure storage: User interaction is not allowed. (-25308)".into(),
                }))
            })
        })),
        (500, Box::new(snap("10e-history-unavailable", &dir))),
        (100, Box::new(|ui| ui.invoke_history_retry())),
        (900, Box::new(snap("10f-history-after-retry", &dir))),
        (100, Box::new(|ui| {
            ui.set_history_query("".into());
            ui.invoke_history_search("".into());
        })),
        (100, Box::new(|ui| ui.set_tab(2))),
        (700, Box::new(snap("11-keys", &dir))),
        (100, Box::new(|_| with_app(|app| app.key_new()))),
        (500, Box::new(snap("11a-key-new", &dir))),
        // typing starts from nothing; without a name, it's the one suggested
        (100, Box::new(|ui| key(ui, "W".into()))),
        (300, Box::new(snap("11a2-key-new-typed", &dir))),
        (100, Box::new(|ui| {
            assert_eq!(ui.get_kd_name(), "W");
            key(ui, Key::Backspace.into());
            assert_eq!(ui.get_kd_name(), "");
        })),
        (100, Box::new(|_| with_app(|app| app.dialog_submit()))),
        (900, Box::new(snap("11b-key-backup-generated", &dir))),
        (100, Box::new(|_| with_app(|app| {
            let st = app.state.borrow();
            let keys = &st.keys.as_ref().expect("the tour's key list").keys;
            assert_eq!(keys.last().map(|k| k.name.clone()), Some(tr!("My key")), "the suggested name isn't used");
        }))),
        (100, Box::new(|ui| {
            ui.set_kd_mode(1);
            ui.invoke_kd_mode_changed(1);
        })),
        (500, Box::new(snap("11c-key-backup-own", &dir))),
        (100, Box::new(|ui| ui.invoke_kd_cancel())),
        (100, Box::new(|_| with_app(|app| app.ui().invoke_contact_add()))),
        (100, Box::new(|ui| {
            let key = lyra::SecretKey::generate().public_key().to_string();
            ui.set_kd_name("Ada".into());
            ui.set_kd_secret(key.clone().into());
            ui.invoke_kd_key_edited(key.into());
        })),
        (500, Box::new(snap("11d-contact-add", &dir))),
        (100, Box::new(|ui| ui.invoke_kd_submit())),
        (400, Box::new(|ui| ui.set_keys_page(0))),
        (100, Box::new(|ui| {
            let id = ui.get_default_key_id();
            ui.set_keys_expanded(id);
        })),
        (700, Box::new(snap("11e-keys-list", &dir))),
        // not by copying, which would replace what's on the clipboard
        (100, Box::new(|_| with_app(|app| app.flash(&tr!("Public key copied"))))),
        (400, Box::new(snap("11e2-key-copied", &dir))),
        (100, Box::new(|ui| {
            let id = ui.get_default_key_id();
            ui.invoke_key_action(id, 3);
        })),
        (700, Box::new(snap("11f-recovery-key", &dir))),
        (100, Box::new(|ui| ui.invoke_kd_submit())),
        (100, Box::new(|ui| {
            let id = ui.get_default_key_id();
            ui.invoke_key_action(id, 6);
        })),
        (500, Box::new(snap("11g-confirm-delete-key", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (400, Box::new(|_| {
            std::thread::spawn(|| {
                let files: Vec<PathBuf> = (1..=12).map(|i| format!("photos/tools/setup {i}.app").into()).collect();
                super::home::ask_unmarked(Path::new("photos.lyra"), &files)
            });
        })),
        (700, Box::new(snap("11g2-unmarked-files", &dir))),
        (100, Box::new(|ui| ui.invoke_unmarked_answered(false))),
        (300, Box::new(|ui| {
            ui.set_skipped_files("~/Documents/Project/latest\n~/Documents/Project/tools/python".into());
            ui.set_skipped_open(true);
        })),
        (600, Box::new(snap("11g3-skipped-links", &dir))),
        (300, Box::new(|ui| ui.set_skipped_open(false))),
        (100, Box::new(|ui| {
            ui.set_keys_expanded("".into());
            ui.set_keys_page(1);
        })),
        (600, Box::new(snap("11h-contacts", &dir))),
        (100, Box::new(|ui| ui.set_keys_page(2))),
        (600, Box::new(snap("11i-transfer", &dir))),
        (100, Box::new(|ui| ui.invoke_key_export())),
        (500, Box::new(snap("11j-export", &dir))),
        (100, Box::new(|ui| ui.invoke_kd_cancel())),
        (100, Box::new(|_| with_app(|app| app.ui().invoke_key_enter_recovery()))),
        (500, Box::new(snap("11k-enter-recovery", &dir))),
        (100, Box::new(|ui| {
            ui.invoke_kd_cancel();
            ui.set_keys_page(0);
        })),
        // mid-way through the sub-tabs fading out: they must still be the
        // Keys ones, not whatever another page would show
        (600, Box::new(|ui| ui.set_tab(1))),
        (120, Box::new(snap("11l-dock-leaving-keys", &dir))),
        (800, Box::new(|ui| ui.set_tab(2))),
        (700, Box::new(|ui| ui.set_tab(3))),
        (900, Box::new(snap("12-settings-general", &dir))),
        (100, Box::new(|ui| ui.set_language_options_open(true))),
        (600, Box::new(snap("12b-language", &dir))),
        // what a translation's badge opens: an AI-generated one if there is one
        (100, Box::new(|ui| {
            let languages = ui.get_languages();
            let unchecked = languages.iter().find(|lang| !lang.checked);
            if let Some(lang) = unchecked.or_else(|| languages.row_data(0)) {
                ui.set_translation_info(lang);
            }
            ui.set_translation_info_open(true);
        })),
        (600, Box::new(snap("12c-translation-info", &dir))),
        (100, Box::new(|ui| ui.set_translation_info_open(false))),
        (100, Box::new(|ui| ui.set_language_options_open(false))),
        (300, Box::new(|_| {})),
        (100, Box::new(|ui| ui.set_settings_page(1))),
        (500, Box::new(snap("13-settings-appearance", &dir))),
        (100, Box::new(|ui| ui.set_settings_page(2))),
        (500, Box::new(snap("14-settings-files", &dir))),
        (100, Box::new(|ui| ui.set_settings_page(3))),
        (500, Box::new(snap("15a-settings-updates", &dir))),
        (100, Box::new(|ui| {
            ui.set_mock_update(true);
            ui.invoke_mock_update_changed();
        })),
        // the update making its entrance, then settled
        (150, Box::new(snap("15b0-update-arriving", &dir))),
        (900, Box::new(snap("15b-settings-updates-mock", &dir))),
        // tall enough for the whole release card: the notes' Markdown
        (100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(1040.0, 1300.0)))),
        (700, Box::new(snap("15b1-release-notes", &dir))),
        (100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(1040.0, 680.0)))),
        // a link in the notes, and the other question that favours Cancel
        (100, Box::new(|ui| ui.invoke_ask_note_link("https://example.com/a/page?from=lyra".into()))),
        (500, Box::new(snap("15b2-confirm-link", &dir))),
        (100, Box::new(|ui| ui.set_confirm_kind(5))),
        (300, Box::new(snap("15b3-confirm-development", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|_| {})),
        // how the levels look: important (banner beside "Lyra", red card),
        // then manual (download by hand)
        (100, Box::new(|ui| {
            ui.set_mock_importance(1);
            with_app(|app| app.show_update_status());
        })),
        (700, Box::new(snap("15b4-update-important", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_kind(11);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15b5-important-reminder", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_open(false);
            ui.set_mock_importance(2);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15b6-update-manual", &dir))),
        (100, Box::new(|ui| {
            ui.set_mock_importance(3);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15e1-update-newer-format", &dir))),
        // a newer release that can't be installed, with one that can
        (100, Box::new(|ui| {
            ui.set_mock_importance(0);
            ui.set_mock_blocked(2);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15e2-blocked-and-update", &dir))),
        // without one, and the message for each
        (100, Box::new(|ui| {
            ui.set_mock_update(false);
            ui.set_mock_blocked(1);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15e3-blocked-only", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_kind(12);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15e4-blocked-message", &dir))),
        // the newest release is for other systems, with and without another
        (100, Box::new(|ui| {
            ui.set_confirm_open(false);
            ui.set_mock_blocked(4);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15e4b-other-system-only", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(true))),
        (500, Box::new(snap("15e4c-other-system-message", &dir))),
        // it was installed, didn't start, and was replaced again
        (100, Box::new(|ui| {
            ui.set_confirm_open(false);
            ui.set_mock_update(true);
            ui.set_mock_blocked(0);
            ui.set_mock_failure(2);
            with_app(|app| app.show_update_status());
        })),
        (600, Box::new(snap("15e4d-did-not-start", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_kind(14);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15e4e-did-not-start-message", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_open(false);
            ui.set_confirm_kind(12);
            ui.set_mock_failure(0);
            ui.set_mock_update(true);
            ui.set_mock_blocked(3);
            with_app(|app| app.show_update_status());
        })),
        (700, Box::new(snap("15e5-wrong-key", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(true))),
        (500, Box::new(snap("15e6-wrong-key-message", &dir))),
        (100, Box::new(|ui| {
            ui.set_confirm_open(false);
            ui.set_settings_page(5);
        })),
        (600, Box::new(snap("15e7-development", &dir))),
        (100, Box::new(|ui| {
            ui.set_mock_blocked(0);
            ui.set_settings_page(3);
        })),
        // the progress window, mid-download, then a failure
        (100, Box::new(|ui| {
            ui.set_mock_importance(0);
            with_app(|app| app.show_update_status());
            ui.set_install_version(ui.get_update_version());
            ui.set_install_step(1);
            ui.set_install_progress(0.42);
            ui.set_install_detail("10.1 MB of 24.0 MB".into());
            ui.set_install_open(true);
        })),
        (600, Box::new(snap("15b7-installing", &dir))),
        (100, Box::new(|ui| {
            ui.set_install_step(5);
            ui.set_install_error(tr!("The download does not match the signed release.").into());
            ui.set_install_fallback(true);
        })),
        (500, Box::new(snap("15b8-install-failed", &dir))),
        (100, Box::new(|ui| ui.set_install_open(false))),
        (300, Box::new(|_| {})),
        (100, Box::new(|ui| ui.set_update_options_open(true))),
        (600, Box::new(snap("15b2-update-options", &dir))),
        // a link in there asks first; Escape closes only the question, then
        // the window under it
        (100, Box::new(|ui| ui.invoke_ask_page(WebPage::InstalledRelease))),
        (500, Box::new(snap("15b2b-confirm-release-page", &dir))),
        (100, Box::new(|ui| key(ui, Key::Escape.into()))),
        (300, Box::new(|ui| {
            assert!(!ui.get_confirm_open(), "Escape didn't close the question");
            assert!(ui.get_update_options_open(), "Escape closed the options too");
            key(ui, Key::Escape.into());
        })),
        (300, Box::new(|ui| assert!(!ui.get_update_options_open(), "the keyboard didn't go back to the options"))),
        (300, Box::new(|_| {})),
        // a new release arriving away from the Updates page: the dot on its
        // tab, or on Settings while that's closed
        (100, Box::new(|ui| {
            ui.set_settings_page(4);
            ui.invoke_mock_update_changed();
        })),
        (700, Box::new(snap("15b3-update-notification", &dir))),
        (100, Box::new(|ui| ui.set_tab(1))),
        (900, Box::new(snap("15b9-update-notification-closed", &dir))),
        (100, Box::new(|ui| ui.set_tab(3))),
        (700, Box::new(|_| {})),
        (100, Box::new(|ui| {
            ui.set_mock_update(false);
            with_app(|app| app.show_update_status());
        })),
        (500, Box::new(snap("15c-settings-about", &dir))),
        // "Copied" goes away by itself (without touching the real clipboard)
        (100, Box::new(|ui| ui.set_build_copy_state(1))),
        (300, Box::new(snap("15c0-build-copied", &dir))),
        (2500, Box::new(|ui| assert_eq!(ui.get_build_copy_state(), 0, "\"Copied\" is still shown"))),
        // and again, now that the timer has run once
        (100, Box::new(|ui| ui.set_build_copy_state(1))),
        (2800, Box::new(|ui| assert_eq!(ui.get_build_copy_state(), 0, "\"Copied\" is still shown"))),
        // clicking the logo opens the details; then the end of them
        (100, Box::new(|ui| {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            let position = slint::LogicalPosition::new(size.width - 80.0, 118.0);
            let button = PointerEventButton::Left;
            ui.window().dispatch_event(WindowEvent::PointerMoved { position });
            ui.window().dispatch_event(WindowEvent::PointerPressed { position, button });
            ui.window().dispatch_event(WindowEvent::PointerReleased { position, button });
        })),
        (600, Box::new(snap("15c1-version-details", &dir))),
        (100, Box::new(|ui| {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            let position = slint::LogicalPosition::new(size.width / 2.0, size.height / 2.0);
            ui.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: -5000.0 });
        })),
        (600, Box::new(snap("15c1b-version-details-end", &dir))),
        (100, Box::new(|ui| ui.set_version_details_open(false))),
        (100, Box::new(|ui| {
            ui.set_confirm_kind(1);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15c2-confirm-settings-file", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|ui| {
            ui.set_confirm_kind(2);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15c3-confirm-clear-history", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|ui| {
            ui.set_confirm_kind(3);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15c4-confirm-history-off", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|ui| {
            ui.set_confirm_kind(4);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15c5-confirm-start-over", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|ui| {
            ui.set_confirm_kind(17);
            ui.set_confirm_open(true);
        })),
        (500, Box::new(snap("15c5b-confirm-short-passwords", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (300, Box::new(|ui| ui.invoke_ask_page(WebPage::License))),
        (500, Box::new(snap("15c6-confirm-license", &dir))),
        (100, Box::new(|ui| ui.set_confirm_open(false))),
        (100, Box::new(|ui| ui.set_settings_page(0))),
        (500, Box::new(snap("15d-settings-general", &dir))),
        // another theme or accent shows everywhere at once
        (100, Box::new(|ui| changes_at_once(ui, 1, 0))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| changes_at_once(ui, 1, 1))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| changes_at_once(ui, 2, 7))),
        (600, Box::new(unchanged)),
        // the same with the Language window, History and, without motion, Home
        (100, Box::new(|ui| ui.set_language_options_open(true))),
        (900, Box::new(|_| {})),
        (100, Box::new(|ui| changes_at_once(ui, 1, 3))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| changes_at_once(ui, 2, 1))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| {
            ui.set_language_options_open(false);
            ui.set_tab(1);
        })),
        (900, Box::new(|_| {})),
        (100, Box::new(|ui| changes_at_once(ui, 1, 3))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| changes_at_once(ui, 2, 1))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| {
            ui.set_reduce_motion(true);
            ui.set_tab(0);
        })),
        (1500, Box::new(|_| {})),
        (100, Box::new(|ui| changes_at_once(ui, 1, 3))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| changes_at_once(ui, 2, 1))),
        (600, Box::new(unchanged)),
        (100, Box::new(|ui| {
            ui.set_reduce_motion(false);
            ui.set_tab(3);
            let theme = ui.global::<Theme>();
            theme.set_mode(0);
            theme.set_accent_index(0);
        })),
        (100, Box::new(|ui| ui.set_tab(0))),
        (900, Box::new(snap("16-home-again", &dir))),
        // light mode, another accent (not saved: only the settings page saves)
        (100, Box::new(|ui| {
            let theme = ui.global::<Theme>();
            theme.set_mode(1);
            theme.set_accent_index(9);
        })),
        (900, Box::new(snap("17-home-light", &dir))),
        (100, Box::new(|ui| {
            ui.set_tab(3);
            ui.set_settings_page(1);
        })),
        (900, Box::new(snap("18-appearance-light", &dir))),
        // its colour shows everywhere while it's picked; Cancel undoes that
        (100, Box::new(|ui| ui.set_accent_picker_open(true))),
        (600, Box::new(snap("18b-custom-accent-light", &dir))),
        // a typed code replaces the one in the field
        (100, Box::new(|ui| {
            for c in "#2f80ed".chars() {
                key(ui, c.into());
            }
        })),
        (300, Box::new(|ui| {
            let typed = ui.global::<Theme>().get_custom_accent();
            assert_eq!(typed, slint::Color::from_rgb_u8(0x2f, 0x80, 0xed), "the typed colour isn't in use");
            // then the bottom of the wheel, which is cyan
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            let (x, y) = (size.width / 2.0 - 134.0, size.height / 2.0 + 90.0);
            press(ui, x, y);
            release(ui, x, y);
        })),
        (300, Box::new(|ui| {
            let c = ui.global::<Theme>().get_custom_accent();
            assert!(c.red() < 60 && c.green() > 200 && c.blue() > 200, "the wheel picked {c:?}");
        })),
        (100, Box::new(snap("18b2-custom-accent-wheel", &dir))),
        (100, Box::new(|ui| key(ui, Key::Escape.into()))),
        (600, Box::new(|ui| {
            assert!(!ui.get_accent_picker_open(), "Escape didn't close the colour picker");
            assert_eq!(ui.global::<Theme>().get_accent_index(), 9, "the accent from before isn't back");
            ui.global::<Theme>().set_accent_index(1);
        })),
        (600, Box::new(snap("18c-high-contrast-light", &dir))),
        (100, Box::new(|ui| ui.global::<Theme>().set_accent_index(9))),
        (100, Box::new(|ui| ui.set_tab(0))),
        (600, Box::new(snap("19-form-light", &dir))),
        // the logo with the version, on paper
        (100, Box::new(|ui| {
            ui.set_tab(3);
            ui.set_settings_page(4);
        })),
        (600, Box::new(snap("19b-about-light", &dir))),
        // the same pages at the smallest and a large window size
        (100, Box::new(|ui| {
            let theme = ui.global::<Theme>();
            theme.set_mode(2);
            theme.set_accent_index(0);
            ui.window().set_size(slint::LogicalSize::new(920.0, 580.0));
            ui.set_tab(1);
            ui.set_history_expanded(1);
        })),
        (900, Box::new(snap("20-narrow-history", &dir))),
        (100, Box::new(|ui| {
            ui.set_tab(3);
            ui.set_settings_page(0);
        })),
        // the tab bar at its tightest, without the Development tab and with
        // it (which needs a slightly wider window)
        (100, Box::new(|ui| ui.set_dev_options(false))),
        (700, Box::new(snap("21-narrow-general", &dir))),
        (100, Box::new(|ui| {
            ui.set_dev_options(true);
            ui.window().set_size(slint::LogicalSize::new(1000.0, 580.0));
        })),
        (700, Box::new(snap("21b-narrow-development", &dir))),
        (100, Box::new(|ui| {
            ui.set_dev_options(false);
            ui.window().set_size(slint::LogicalSize::new(920.0, 580.0));
        })),
        (100, Box::new(|ui| ui.set_tab(2))),
        (700, Box::new(snap("22-narrow-keys", &dir))),
        (100, Box::new(|ui| {
            ui.window().set_size(slint::LogicalSize::new(1600.0, 940.0));
            ui.set_tab(1);
        })),
        (900, Box::new(snap("23-wide-history", &dir))),
        (100, Box::new(|ui| {
            ui.set_tab(3);
            ui.set_settings_page(3);
        })),
        (700, Box::new(snap("24-wide-updates", &dir))),
        (100, Box::new(|ui| ui.set_tab(2))),
        (700, Box::new(snap("25-wide-keys", &dir))),
        // encrypt with a key, then open it again without a password
        (100, Box::new(move |ui| {
            ui.window().set_size(slint::LogicalSize::new(1040.0, 680.0));
            with_app(|app| {
                app.clear();
                app.stage(s3);
            });
            ui.set_lock_mode(1);
        })),
        (300, Box::new(|ui| ui.invoke_lock_toggled(1))),
        (600, Box::new(snap("26-lock-with-keys", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit(None)))),
        (3000, Box::new(snap("27-key-encrypted", &dir))),
        // files and packages staged together, then both packages opened at once
        (600, Box::new(move |_| with_app(|app| {
            app.clear();
            app.stage(mixed);
        }))),
        (1200, Box::new(snap("27a-mixed-staged", &dir))),
        (100, Box::new(|ui| ui.invoke_mode_changed(true))),
        (900, Box::new(snap("27b-several-packages", &dir))),
        (100, Box::new(|ui| ui.set_password("correct horse".into()))),
        (100, Box::new(|_| with_app(|app| app.submit(None)))),
        (300, Box::new(snap("27c-checking", &dir))),
        (6000, Box::new(snap("27e-several-decrypted", &dir))),
        (600, Box::new(move |_| with_app(|app| {
            app.clear();
            app.stage(vec![key_pkg]);
        }))),
        (700, Box::new(snap("28-key-package", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit(None)))),
        (3000, Box::new(snap("29-key-decrypted", &dir))),
        (100, Box::new(|_| finish())),
    ];
    run_steps(steps);
}

thread_local! {
    /// The next step waits until nothing is running any more.
    static WAITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// The window right after the theme changed, for [`unchanged`].
    static AT_ONCE: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn pixels(ui: &AppWindow) -> Vec<u8> {
    ui.window().take_snapshot().expect("a snapshot").as_bytes().to_vec()
}

/// Changes the theme and the accent, and keeps what that looks like at once.
fn changes_at_once(ui: &AppWindow, mode: i32, accent: i32) {
    let before = pixels(ui);
    let theme = ui.global::<Theme>();
    theme.set_mode(mode);
    theme.set_accent_index(accent);
    let now = pixels(ui);
    assert!(now != before, "the theme didn't change");
    AT_ONCE.set(now);
}

/// Nothing was still on its way to its new colour.
fn unchanged(ui: &AppWindow) {
    let late = pixels(ui).chunks(4).zip(AT_ONCE.take().chunks(4)).filter(|(a, b)| a != b).count();
    assert_eq!(late, 0, "pixels that changed colour late");
}

/// Waits for a job, or for a password to be tried on several packages. How
/// long either takes depends on the computer, and on what else it's doing.
fn wait(steps: &mut Vec<Step>) {
    steps.push((100, Box::new(|_| WAITING.set(true))));
}

pub fn run_steps(mut steps: Vec<Step>) {
    if steps.is_empty() {
        return;
    }
    if WAITING.get() {
        with_app(|app| WAITING.set(app.ui().get_phase() == Phase::Working || app.ui().get_checking()));
        return slint::Timer::single_shot(Duration::from_millis(50), || run_steps(steps));
    }
    let (delay, step) = steps.remove(0);
    slint::Timer::single_shot(Duration::from_millis(delay), move || {
        with_app(|app| step(&app.ui()));
        run_steps(steps);
    });
}

/// Snapshots in quick succession, to see how something moves.
fn film(steps: &mut Vec<Step>, dir: &Path, name: &str, frames: usize, every: u64) {
    for k in 0..frames {
        let path = dir.join(format!("{name}-{k:02}.bmp"));
        steps.push((every, Box::new(move |ui| save_snapshot(ui, &path))));
    }
}

/// What happens on Home between dropping files and how it went, in slow
/// motion: `LYRA_TOUR_HOME=<dir> cargo run`. With `LYRA_TOUR_PART` set to
/// `1` to `6` only that part of it, so that they can run side by side.
pub fn start_home_if_requested() {
    let Some(dir) = std::env::var_os("LYRA_TOUR_HOME").map(PathBuf::from) else { return };
    let samples = make_samples(&dir).expect("create tour samples");
    let part = std::env::var("LYRA_TOUR_PART").unwrap_or_default();
    let mut steps: Vec<Step> = Vec::new();
    let parts: [fn(&mut Vec<Step>, &Path, &[PathBuf]); 6] =
        [home_staging, home_success, home_failure, home_packages, home_sizes, home_blocked];
    for (k, add) in parts.into_iter().enumerate() {
        if part.is_empty() || part == (k + 1).to_string() {
            add(&mut steps, &dir, &samples);
            steps.push((100, Box::new(|_| with_app(|app| app.clear()))));
        }
    }
    steps.push((100, Box::new(|_| finish())));
    run_steps(steps);
}

fn snap(dir: &Path, name: &str) -> Box<dyn FnOnce(&AppWindow)> {
    let path = dir.join(format!("{name}.bmp"));
    Box::new(move |ui| save_snapshot(ui, &path))
}

pub fn stage(paths: &[PathBuf]) -> Box<dyn FnOnce(&AppWindow)> {
    let paths = paths.to_vec();
    Box::new(move |_| with_app(|app| app.stage(paths)))
}

pub fn passwords(ui: &AppWindow) {
    ui.set_password("correct horse".into());
    ui.set_confirm("correct horse".into());
}

fn submit(_: &AppWindow) {
    with_app(|app| app.submit(None));
}

/// Files land, one is picked, and the form can't go ahead.
fn home_staging(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    steps.push((900, snap(dir, "h01-idle")));
    steps.push((100, stage(samples)));
    film(steps, dir, "h02-landing", 12, 50);
    steps.push((2600, snap(dir, "h03-staged")));
    // the second row selected, the pointer on the fourth
    steps.push((100, Box::new(|ui| {
        press(ui, 200.0, 198.0);
        release(ui, 200.0, 198.0);
        move_to(ui, 260.0, 286.0);
    })));
    steps.push((2000, snap(dir, "h04-selected")));
    steps.push((100, Box::new(|ui| {
        move_pointer(ui, None);
        ui.invoke_deselect();
    })));
    steps.push((300, Box::new(submit)));
    film(steps, dir, "h05-refused", 8, 50);
    steps.push((900, Box::new(|ui| {
        ui.set_password("correct horse".into());
        ui.set_confirm("correct house".into());
    })));
    steps.push((100, Box::new(submit)));
    steps.push((900, snap(dir, "h06-mismatch")));
    // files from outside over the window
    steps.push((100, Box::new(|ui| ui.set_drag_over(true))));
    steps.push((900, snap(dir, "h07-adding")));
    steps.push((100, Box::new(|ui| ui.set_drag_over(false))));
    // partway through is only pretended, as these files are done too quickly
    steps.push((100, Box::new(|ui| {
        ui.set_form_error("".into());
        ui.set_work_prep(tr!("Deriving key from password").into());
        ui.set_work_caption(tr!("Encrypting {}", trn!("{n} file", "{n} files", 6)).into());
        ui.set_progress(0.0);
        ui.set_phase(Phase::Working);
        with_app(|app| {
            for (i, share) in [0.0, 0.1, 0.2, 0.3, 0.8, 0.9, 1.0].windows(2).enumerate() {
                let mut row = app.list_rows.row_data(i).expect("a row for each sample");
                (row.from, row.to) = (share[0], share[1]);
                app.list_rows.set_row_data(i, row);
            }
        });
    })));
    steps.push((900, snap(dir, "h08-key")));
    steps.push((100, Box::new(|ui| ui.set_progress(0.46))));
    steps.push((900, snap(dir, "h08-working")));
    steps.push((100, Box::new(|ui| ui.set_phase(Phase::Staged))));
}

/// A job from the button to how it went: first with nothing left to do, then
/// with the files staying on the list, as one of the settings has it, and
/// then with more files dropped before it has come to its end.
fn home_success(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    steps.push((400, stage(samples)));
    steps.push((1500, Box::new(passwords)));
    steps.push((100, Box::new(submit)));
    film(steps, dir, "h09-ending", 56, 40);
    wait(steps);
    steps.push((3000, snap(dir, "h10-done")));
    let few = stage(&samples[..3]);
    steps.push((100, Box::new(move |ui| {
        with_app(|app| app.state.borrow_mut().settings.clear_after = false);
        few(ui);
        passwords(ui);
    })));
    steps.push((900, Box::new(submit)));
    film(steps, dir, "h16-staying", 24, 100);
    wait(steps);
    steps.push((2600, snap(dir, "h17-stayed")));
    let few = stage(&samples[..2]);
    steps.push((100, Box::new(move |ui| {
        with_app(|app| {
            app.state.borrow_mut().settings.clear_after = true;
            app.clear();
        });
        few(ui);
        passwords(ui);
    })));
    steps.push((900, Box::new(submit)));
    let more = samples[2..5].to_vec();
    let dropped = std::rc::Rc::new(std::cell::Cell::new(false));
    for _ in 0..250 {
        let (more, dropped) = (more.clone(), dropped.clone());
        steps.push((20, Box::new(move |ui| {
            if ui.get_gathering() && !dropped.replace(true) {
                with_app(|app| app.stage(more));
            }
        })));
    }
    steps.push((1500, snap(dir, "h18-dropped-meanwhile")));
    steps.push((100, Box::new(move |ui| {
        assert!(dropped.get(), "the strings never drew the files together");
        with_app(|app| assert_eq!(app.list_rows.row_count(), 3));
        assert!(ui.get_phase() == Phase::Staged && !ui.get_gathering());
    })));
}

/// A package with a wrong password, and then the right one.
fn home_failure(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    steps.push((400, stage(&[make_package(dir, "letters", &samples[..3])])));
    steps.push((1200, snap(dir, "h11-package")));
    steps.push((100, Box::new(|ui| ui.set_password("wrong guess".into()))));
    steps.push((100, Box::new(submit)));
    film(steps, dir, "h12-failing", 32, 60);
    wait(steps);
    steps.push((1500, snap(dir, "h13-failed")));
    steps.push((100, Box::new(|ui| key(ui, 'c'.into()))));
    film(steps, dir, "h14-recovering", 7, 50);
    steps.push((100, Box::new(|ui| ui.set_password("correct horse".into()))));
    steps.push((100, Box::new(submit)));
    wait(steps);
    steps.push((3000, snap(dir, "h15-decrypted")));
}

/// Files and packages together, locked with keys and passwords, and one of
/// them damaged.
fn home_packages(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    steps.push((400, stage(&samples[..2])));
    steps.push((900, Box::new(|ui| ui.set_lock_mode(1))));
    steps.push((400, snap(dir, "h20-no-key")));
    steps.push((100, Box::new(|_| with_app(|app| app.key_new()))));
    steps.push((100, Box::new(|_| with_app(|app| app.dialog_submit()))));
    steps.push((900, Box::new(|ui| ui.invoke_kd_cancel())));
    steps.push((600, snap(dir, "h21-lock-with-keys")));
    steps.push((100, Box::new(submit)));
    wait(steps);
    steps.push((2000, snap(dir, "h22-locked")));

    let letters = make_package(dir, "letters", &samples[..3]);
    let scans = make_package(dir, "scans", &samples[4..5]);
    // enough is left of it to try the password on
    let damaged = make_package(dir, "damaged", &samples[4..5]);
    let whole = fs::read(&damaged).expect("read the tour's package");
    fs::write(&damaged, &whole[..whole.len() / 2]).expect("damage the tour's package");
    let mixed = [samples[2].clone(), letters, damaged, scans, dir.join("samples/samples.lyra")];
    steps.push((100, stage(&mixed)));
    steps.push((1400, snap(dir, "h23-mixed")));
    steps.push((100, Box::new(|ui| ui.invoke_mode_changed(true))));
    steps.push((900, snap(dir, "h24-packages")));
    steps.push((100, Box::new(|ui| ui.set_password("wrong guess".into()))));
    steps.push((100, Box::new(submit)));
    steps.push((300, snap(dir, "h25-checking")));
    wait(steps);
    steps.push((1000, snap(dir, "h26-wrong-password")));
    steps.push((100, Box::new(|ui| ui.set_password("correct horse".into()))));
    steps.push((100, Box::new(submit)));
    // first it's tried on all of them, and then they're opened
    wait(steps);
    steps.push((400, snap(dir, "h27-ringing")));
    steps.push((2600, snap(dir, "h27-one-failed")));
    steps.push((100, Box::new(|ui| ui.set_confirm_open(false))));
    steps.push((400, snap(dir, "h27-one-failed-closed")));
    steps.push((100, Box::new(|ui| ui.invoke_mode_changed(false))));
    steps.push((900, snap(dir, "h28-the-file-left")));
}

/// The smallest window and a large one, with more files than fit.
fn home_sizes(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    let size = |w, h| move |ui: &AppWindow| ui.window().set_size(slint::LogicalSize::new(w, h));
    let many: Vec<PathBuf> = (1..=40)
        .map(|k| {
            let path = dir.join("samples").join(format!("page {k}.txt"));
            fs::write(&path, b"tour").expect("create tour sample");
            path
        })
        .collect();
    let few = samples[..2].to_vec();
    steps.push((400, Box::new(size(920.0, 580.0))));
    steps.push((400, stage(&few)));
    steps.push((100, Box::new(submit)));
    steps.push((1500, snap(dir, "h30-small")));
    steps.push((100, stage(&many)));
    steps.push((300, snap(dir, "h31-small-landing")));
    steps.push((1500, snap(dir, "h32-small-many")));
    // the wheel, then a drag with the list partly scrolled
    steps.push((100, Box::new(|ui| {
        ui.window().dispatch_event(WindowEvent::PointerScrolled { position: at(200.0, 300.0), delta_x: 0.0, delta_y: 700.0 });
    })));
    steps.push((900, snap(dir, "h33-small-top")));
    steps.push((100, Box::new(|ui| {
        press(ui, 200.0, 198.0);
        for y in [230.0, 300.0, 360.0, 400.0, 440.0] {
            move_to(ui, 200.0, y);
        }
    })));
    steps.push((300, snap(dir, "h34-small-dragging")));
    steps.push((100, Box::new(|ui| release(ui, 200.0, 440.0))));
    steps.push((1200, snap(dir, "h35-small-dropped")));
    steps.push((100, Box::new(size(1680.0, 1000.0))));
    steps.push((900, snap(dir, "h36-large")));
    steps.push((100, Box::new(|_| with_app(|app| app.merge_all()))));
    steps.push((900, Box::new(passwords)));
    steps.push((100, Box::new(submit)));
    steps.push((700, snap(dir, "h37-large-working")));
    wait(steps);
    steps.push((3000, snap(dir, "h38-large-done")));
    steps.push((100, Box::new(size(1040.0, 680.0))));
}

/// Packages that nothing typed into the form opens.
fn home_blocked(steps: &mut Vec<Step>, dir: &Path, samples: &[PathBuf]) {
    let not_one = dir.join("samples/holiday.lyra");
    fs::write(&not_one, b"not a package").expect("create tour sample");
    let foreign = dir.join("samples/from Ada.lyra");
    let lock = lyra::Lock::Keys(vec![lyra::SecretKey::generate().public_key()]);
    lyra::encrypt_paths_with(&samples[..1], &foreign, lock, &Default::default(), &mut |_, _| {})
        .expect("create the tour's package");
    let damaged = make_package(dir, "damaged", &samples[4..5]);
    let whole = fs::read(&damaged).expect("read the tour's package");
    fs::write(&damaged, &whole[..whole.len() / 2]).expect("damage the tour's package");
    let clear = |ui: &AppWindow| {
        ui.set_confirm_open(false);
        with_app(|app| app.clear());
    };

    steps.push((400, stage(std::slice::from_ref(&not_one))));
    steps.push((1400, snap(dir, "h40-not-a-package")));
    steps.push((100, Box::new(clear)));
    steps.push((400, stage(&[damaged])));
    steps.push((900, Box::new(|ui| ui.set_password("correct horse".into()))));
    steps.push((100, Box::new(submit)));
    wait(steps);
    steps.push((2600, snap(dir, "h41-damaged")));
    // it has the keyboard, not the password behind it
    steps.push((100, Box::new(|ui| key(ui, Key::Escape.into()))));
    steps.push((400, Box::new(|ui| {
        assert!(!ui.get_confirm_open(), "Escape didn't close the pop-up");
        assert!(ui.get_phase() == Phase::Staged, "Escape cleared the list instead");
        key(ui, 'c'.into());
    })));
    steps.push((100, Box::new(|ui| assert_eq!(ui.get_password(), "c", "the password didn't get the keyboard back"))));
    steps.push((100, Box::new(clear)));
    steps.push((400, stage(std::slice::from_ref(&foreign))));
    steps.push((900, Box::new(submit)));
    wait(steps);
    steps.push((2600, snap(dir, "h42-no-matching-key")));
    // Escape closes it, Enter in the form brings it back, and Enter in it
    // goes to where a key is imported
    steps.push((100, Box::new(|ui| key(ui, Key::Escape.into()))));
    steps.push((400, Box::new(|ui| assert!(!ui.get_confirm_open(), "Escape didn't close the pop-up"))));
    steps.push((100, snap(dir, "h42b-closed")));
    steps.push((100, Box::new(|ui| key(ui, Key::Return.into()))));
    steps.push((400, Box::new(|ui| {
        assert!(ui.get_confirm_open(), "the pop-up didn't come back");
        key(ui, Key::Return.into());
    })));
    steps.push((700, Box::new(|ui| assert_eq!((ui.get_confirm_open(), ui.get_tab(), ui.get_keys_page()), (false, 2, 2), "Keys didn't open"))));
    steps.push((100, snap(dir, "h42c-open-keys")));
    steps.push((100, Box::new(clear)));
    steps.push((400, stage(&[not_one, foreign])));
    steps.push((1800, snap(dir, "h43-none-can-be-opened")));
    steps.push((100, stage(&samples[..1])));
    steps.push((900, snap(dir, "h44-with-a-file")));
    steps.push((100, Box::new(|ui| ui.set_confirm_open(false))));
    steps.push((400, snap(dir, "h44b-closed")));
    steps.push((100, Box::new(submit)));
    steps.push((100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(920.0, 580.0)))));
    steps.push((900, snap(dir, "h45-small")));
    steps.push((100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(1040.0, 680.0)))));
}

/// A package locked with "correct horse".
pub fn make_package(dir: &Path, name: &str, inputs: &[PathBuf]) -> PathBuf {
    let package = dir.join("samples").join(format!("{name}.lyra"));
    let password = lyra::Lock::Password("correct horse".to_string().into());
    lyra::encrypt_paths_with(inputs, &package, password, &Default::default(), &mut |_, _| {})
        .expect("create the tour's package");
    package
}

/// A short run through grouping alone: `LYRA_TOUR_GROUPS=<dir> cargo run`.
pub fn start_groups_if_requested() {
    let Some(dir) = std::env::var_os("LYRA_TOUR_GROUPS").map(PathBuf::from) else { return };
    let samples = make_samples(&dir).expect("create tour samples");
    let snap = |name: &'static str, dir: &Path| {
        let dir = dir.to_path_buf();
        move |ui: &AppWindow| save_snapshot(ui, &dir.join(format!("{name}.bmp")))
    };
    let first = samples[..4].to_vec();
    let later = samples[4..].to_vec();
    let many: Vec<PathBuf> = (1..=14)
        .map(|k| {
            let path = dir.join("samples").join(format!("page {k}.txt"));
            fs::write(&path, b"tour").expect("create tour sample");
            path
        })
        .collect();
    let steps: Vec<Step> = vec![
        (300, Box::new(move |_| with_app(|app| app.stage(first)))),
        (1500, Box::new(snap("g1-one-group", &dir))),
        // click the second row, Shift-click the third (rows start at y 132)
        (100, Box::new(|ui| {
            press(ui, 200.0, 198.0);
            release(ui, 200.0, 198.0);
            ui.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
            press(ui, 200.0, 242.0);
            release(ui, 200.0, 242.0);
            ui.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
        })),
        (300, Box::new(snap("g2-selected", &dir))),
        // both dragged below the list: a group of their own
        (100, Box::new(|ui| {
            press(ui, 200.0, 242.0);
            for y in [260.0, 300.0, 340.0, 380.0] {
                move_to(ui, 200.0, y);
            }
        })),
        (300, Box::new(snap("g3-dragging", &dir))),
        (100, Box::new(|ui| release(ui, 200.0, 380.0))),
        (600, Box::new(snap("g4-two-groups", &dir))),
        // files added now start a third group
        (100, Box::new(move |_| with_app(|app| app.stage(later)))),
        (900, Box::new(snap("g5-three-groups", &dir))),
        (100, Box::new(|ui| {
            ui.set_password("correct horse".into());
            ui.set_confirm("correct horse".into());
        })),
        // only the second one: the others stay
        (100, Box::new(|_| with_app(|app| app.submit(Some(1))))),
        (4000, Box::new(snap("g6-one-encrypted", &dir))),
        // typed for real: the password has the focus, Enter goes on to the
        // second field and then ahead
        (100, Box::new(|ui| {
            for _ in 0..2 {
                for c in "correct horse".chars() {
                    key(ui, c.into());
                }
                key(ui, Key::Return.into());
            }
        })),
        (6000, Box::new(snap("g7-rest-encrypted", &dir))),
        (100, Box::new(move |_| with_app(|app| app.stage(many)))),
        (600, Box::new(snap("g8-many", &dir))),
        (100, Box::new(|ui| ui.invoke_select_step(-1, false))),
        (400, Box::new(snap("g9-scrolled-to-end", &dir))),
        (100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(920.0, 580.0)))),
        (100, Box::new(|_| with_app(|app| app.split_all()))),
        (600, Box::new(snap("g10-split-small", &dir))),
        (100, Box::new(|_| with_app(|app| app.merge_all()))),
        (600, Box::new(snap("g11-merged", &dir))),
        (100, Box::new(|_| finish())),
    ];
    run_steps(steps);
}

fn at(x: f32, y: f32) -> slint::LogicalPosition {
    slint::LogicalPosition::new(x, y)
}

fn press(ui: &AppWindow, x: f32, y: f32) {
    move_to(ui, x, y);
    ui.window().dispatch_event(WindowEvent::PointerPressed { position: at(x, y), button: PointerEventButton::Left });
}

fn move_to(ui: &AppWindow, x: f32, y: f32) {
    ui.window().dispatch_event(WindowEvent::PointerMoved { position: at(x, y) });
}

fn release(ui: &AppWindow, x: f32, y: f32) {
    ui.window().dispatch_event(WindowEvent::PointerReleased { position: at(x, y), button: PointerEventButton::Left });
}

fn key(ui: &AppWindow, text: slint::SharedString) {
    ui.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window().dispatch_event(WindowEvent::KeyReleased { text });
}

pub fn make_samples(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let root = dir.join("samples");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("Holiday photos/2026"))?;
    let mut paths = Vec::new();
    for (name, size) in [
        ("Quarterly report.pdf", 48_000),
        ("budget-2026.xlsx", 22_000),
        ("notes.txt", 900),
        ("demo take 3.flac", 24_000_000),
        ("id-scan.png", 310_000),
    ] {
        let p = root.join(name);
        fs::write(&p, vec![0x5a; size])?;
        paths.push(p);
    }
    for i in 0..4 {
        fs::write(root.join(format!("Holiday photos/2026/IMG_{i:04}.jpg")), vec![1; 80_000])?;
    }
    paths.push(root.join("Holiday photos"));
    Ok(paths)
}

/// Snapshots still being written.
static WRITING: std::sync::Mutex<Vec<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(Vec::new());

/// Written in the background, so the next one of a film isn't held up.
pub fn save_snapshot(ui: &AppWindow, path: &Path) {
    let Ok(buf) = ui.window().take_snapshot() else {
        eprintln!("snapshot failed: {}", path.display());
        return;
    };
    let path = path.to_path_buf();
    WRITING.lock().unwrap().push(std::thread::spawn(move || write_bmp(&buf, &path)));
}

/// The end of a tour, once every snapshot is there.
pub fn finish() {
    for writing in WRITING.lock().unwrap().drain(..) {
        let _ = writing.join();
    }
    let _ = slint::quit_event_loop();
}

/// Writes a 32-bit top-down BMP (no image crate needed).
fn write_bmp(buf: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, path: &Path) {
    let (w, h) = (buf.width(), buf.height());
    let mut out = Vec::with_capacity(54 + (w * h * 4) as usize);
    let data_len = w * h * 4;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + data_len).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for px in buf.as_slice() {
        out.extend_from_slice(&[px.b, px.g, px.r, px.a]);
    }
    let _ = fs::write(path, out);
    eprintln!("saved {}", path.display());
}

/// Moves a pretend pointer to a place in the window, or out of it.
fn move_pointer(ui: &AppWindow, to: Option<(f32, f32)>) {
    use slint::platform::WindowEvent;
    ui.window().dispatch_event(match to {
        Some((x, y)) => WindowEvent::PointerMoved { position: slint::LogicalPosition::new(x, y) },
        None => WindowEvent::PointerExited,
    });
}
