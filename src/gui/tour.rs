//! Debug-only visual tour: `LYRA_TOUR=<dir> cargo run` walks the UI through
//! every state with sample files and saves a snapshot of each to `<dir>`.
//! Lets us review the design without clicking through it by hand.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::{ComponentHandle, Model};

use super::i18n::tr;
use super::{AppWindow, Theme, with_app};

type Step = (u64, Box<dyn FnOnce(&AppWindow)>);

/// The tour's throwaway history key: one per run, so reopening works.
pub fn history_key() -> age::pq::Identity {
    static KEY: std::sync::OnceLock<age::pq::Identity> = std::sync::OnceLock::new();
    KEY.get_or_init(age::pq::Identity::generate).clone()
}

/// Where the tour keeps its throwaway history; starts fresh every run.
pub fn history_path() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LYRA_TOUR")?).join("history.age");
    static FRESH: std::sync::Once = std::sync::Once::new();
    FRESH.call_once(|| {
        let _ = fs::remove_file(&path);
    });
    Some(path)
}

/// Where the tour keeps its key list (its secret keys stay in memory).
pub fn keys_path() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LYRA_TOUR")?).join("keys.json");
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
        (100, Box::new(|ui| ui.set_drag_over(true))),
        (900, Box::new(snap("02-hover", &dir))),
        (100, Box::new(move |_| with_app(|app| {
            app.ui().set_drag_over(false);
            app.stage(s2);
        }))),
        (350, Box::new(snap("03-dropping", &dir))),
        (1500, Box::new(snap("04-staged", &dir))),
        (100, Box::new(|_| with_app(|app| app.open_sheet()))),
        (100, Box::new(|ui| {
            ui.set_password("correct horse".into());
            ui.set_confirm("correct horse".into());
        })),
        (600, Box::new(snap("05-sheet", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (1500, Box::new(snap("06-working", &dir))),
        (2200, Box::new(snap("07-success", &dir))),
        (100, Box::new(|_| with_app(|app| app.dismiss()))),
        (600, Box::new(move |_| with_app(|app| app.stage(vec![pkg])))),
        (1200, Box::new(snap("08-staged-package", &dir))),
        (100, Box::new(|_| with_app(|app| app.open_sheet()))),
        (100, Box::new(|ui| ui.set_password("wrong guess".into()))),
        (500, Box::new(snap("09-sheet-decrypt", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (4200, Box::new(snap("10-failure", &dir))),
        (100, Box::new(|_| with_app(|app| app.dismiss()))),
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
                        "Lyra wasn't given access to {}, where the key that locks your history is kept.",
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
        (100, Box::new(|_| with_app(|app| app.dialog_submit()))),
        (900, Box::new(snap("11b-key-backup-generated", &dir))),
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
        (500, Box::new(snap("15b-settings-updates-mock", &dir))),
        // tall enough for the whole release card: the notes' Markdown
        (100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(1040.0, 1300.0)))),
        (700, Box::new(snap("15b1-release-notes", &dir))),
        (100, Box::new(|ui| ui.window().set_size(slint::LogicalSize::new(1040.0, 680.0)))),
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
            ui.set_install_error(tr!("The download doesn't match the signed release, so it wasn't installed.").into());
            ui.set_install_fallback(true);
        })),
        (500, Box::new(snap("15b8-install-failed", &dir))),
        (100, Box::new(|ui| ui.set_install_open(false))),
        (300, Box::new(|_| {})),
        (100, Box::new(|ui| ui.set_update_options_open(true))),
        (600, Box::new(snap("15b2-update-options", &dir))),
        (100, Box::new(|ui| ui.set_update_options_open(false))),
        (300, Box::new(|_| {})),
        // a new release arriving away from the Updates page: the badge's dot
        (100, Box::new(|ui| {
            ui.set_settings_page(4);
            ui.invoke_mock_update_changed();
        })),
        (700, Box::new(snap("15b3-update-notification", &dir))),
        (100, Box::new(|ui| {
            ui.set_mock_update(false);
            with_app(|app| app.show_update_status());
        })),
        (500, Box::new(snap("15c-settings-about", &dir))),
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
        (100, Box::new(|ui| ui.set_settings_page(0))),
        (500, Box::new(snap("15d-settings-general", &dir))),
        (100, Box::new(|ui| ui.set_tab(0))),
        (900, Box::new(snap("16-home-again", &dir))),
        // light mode, another accent (not saved: only the settings page saves)
        (100, Box::new(|ui| {
            let theme = ui.global::<Theme>();
            theme.set_mode(1);
            theme.set_accent_index(3);
        })),
        (900, Box::new(snap("17-home-light", &dir))),
        (100, Box::new(|ui| {
            ui.set_tab(3);
            ui.set_settings_page(1);
        })),
        (900, Box::new(snap("18-appearance-light", &dir))),
        (100, Box::new(|_| with_app(|app| app.open_sheet()))),
        (600, Box::new(snap("19-sheet-light", &dir))),
        // the same pages at the smallest and a large window size
        (100, Box::new(|ui| {
            ui.set_sheet_open(false);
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
        (700, Box::new(snap("21-narrow-general", &dir))),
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
                app.ui().set_phase(super::Phase::Staged);
                app.clear();
                app.stage(s3);
                app.open_sheet();
            });
            ui.set_lock_mode(1);
        })),
        (300, Box::new(|ui| ui.invoke_lock_toggled(1))),
        (600, Box::new(snap("26-sheet-keys", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (3000, Box::new(snap("27-key-encrypted", &dir))),
        (100, Box::new(|_| with_app(|app| app.dismiss()))),
        // files and packages staged together, then both packages opened at once
        (600, Box::new(move |_| with_app(|app| {
            app.clear();
            app.stage(mixed);
        }))),
        (1200, Box::new(snap("27a-mixed-staged", &dir))),
        (100, Box::new(|_| with_app(|app| app.open_sheet_for(true)))),
        (900, Box::new(snap("27b-sheet-several", &dir))),
        (100, Box::new(|ui| ui.set_password("correct horse".into()))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (300, Box::new(snap("27c-sheet-checking", &dir))),
        (3000, Box::new(snap("27d-sheet-unlocked", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (4500, Box::new(snap("27e-several-decrypted", &dir))),
        (100, Box::new(|_| with_app(|app| app.dismiss()))),
        (900, Box::new(snap("27f-left-staged", &dir))),
        (600, Box::new(move |_| with_app(|app| {
            app.clear();
            app.stage(vec![key_pkg]);
            app.open_sheet();
        }))),
        (700, Box::new(snap("28-sheet-key-package", &dir))),
        (100, Box::new(|_| with_app(|app| app.submit()))),
        (3000, Box::new(snap("29-key-decrypted", &dir))),
        (100, Box::new(|_| {
            let _ = slint::quit_event_loop();
        })),
    ];
    run_steps(steps);
}

fn run_steps(mut steps: Vec<Step>) {
    if steps.is_empty() {
        return;
    }
    let (delay, step) = steps.remove(0);
    slint::Timer::single_shot(Duration::from_millis(delay), move || {
        with_app(|app| step(&app.ui()));
        run_steps(steps);
    });
}

/// A short run through the staged pane's shapes: `LYRA_TOUR_PANE=<dir> cargo
/// run`. It sets the UI directly, so the settings file is left alone.
pub fn start_pane_if_requested() {
    let Some(dir) = std::env::var_os("LYRA_TOUR_PANE").map(PathBuf::from) else { return };
    let samples = make_samples(&dir).expect("create tour samples");
    let snap = |name: &'static str, dir: &Path| {
        let dir = dir.to_path_buf();
        move |ui: &AppWindow| save_snapshot(ui, &dir.join(format!("{name}.bmp")))
    };
    let first = samples[..4].to_vec();
    let steps: Vec<Step> = vec![
        // tucked away, it pops out as glass when files are staged
        (300, Box::new(|ui| {
            ui.set_pane_left(false);
            ui.set_pane_stretched(false);
            ui.set_pane_auto(true);
            ui.set_pane_width(0.0);
        })),
        // nothing staged, the pointer at the window's edge
        (800, Box::new(snap("p00-tab", &dir))),
        (100, Box::new(|ui| ui.set_pane_peek(true))),
        (110, Box::new(snap("p0a-sliding", &dir))),
        (1000, Box::new(snap("p0-peek-empty", &dir))),
        (100, Box::new(|ui| ui.set_pane_peek(false))),
        (100, Box::new(move |_| with_app(|app| app.stage(first)))),
        (1500, Box::new(snap("p1-floating", &dir))),
        // pulled out wide
        (100, Box::new(|ui| ui.set_pane_width(700.0))),
        (1200, Box::new(snap("p2-wide", &dir))),
        // covering Home: only the list
        (100, Box::new(|ui| ui.set_pane_stretched(true))),
        (1200, Box::new(snap("p3-stretched", &dir))),
        // on the left
        (100, Box::new(|ui| {
            ui.set_pane_stretched(false);
            ui.set_pane_left(true);
            ui.set_pane_width(320.0);
        })),
        (1200, Box::new(snap("p4-left", &dir))),
        // tucked away on the left, never showing itself: Home's own buttons
        (100, Box::new(|ui| {
            ui.set_pane_width(0.0);
            ui.set_pane_auto(false);
            ui.set_pane_floating(false);
        })),
        (1200, Box::new(snap("p5-never-one-group", &dir))),
        (100, Box::new(|_| with_app(|app| {
            app.list_drag(2, 600.0);
            app.drop_item(2);
        }))),
        (1500, Box::new(snap("p6-never-groups", &dir))),
        // a file dragged towards the remove edge (the pane is on the left)
        (100, Box::new(|ui| {
            ui.set_home_drag(true);
            ui.set_home_drag_x(600.0);
        })),
        (600, Box::new(snap("p7-remove-edge", &dir))),
        (100, Box::new(|ui| ui.set_home_drag_x(1000.0))),
        (600, Box::new(snap("p8-remove-armed", &dir))),
        (100, Box::new(|ui| ui.set_home_drag(false))),
        (100, Box::new(|_| {
            let _ = slint::quit_event_loop();
        })),
    ];
    run_steps(steps);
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
    let later = vec![samples[4].clone()];
    let folder = vec![samples[5].clone()];
    let extra_file = dir.join("samples").join("todo.md");
    fs::write(&extra_file, b"- nothing").expect("create tour sample");
    let extra = vec![extra_file];
    // two batches that fill their cards: one past a half card, one past a column
    let batch = |name: &str, n: usize| -> Vec<std::path::PathBuf> {
        (1..=n)
            .map(|k| {
                let path = dir.join("samples").join(format!("{name} {k}.txt"));
                fs::write(&path, b"tour").expect("create tour sample");
                path
            })
            .collect()
    };
    let six = batch("scan", 6);
    let ten = batch("page", 10);
    let steps: Vec<Step> = vec![
        (300, Box::new(move |_| with_app(|app| app.stage(first)))),
        (1500, Box::new(snap("g1-one-group", &dir))),
        // drag the third file below the list: a group of its own
        (100, Box::new(|_| with_app(|app| {
            app.list_drag(2, 600.0);
        }))),
        (300, Box::new(snap("g2-dragging", &dir))),
        (100, Box::new(|_| with_app(|app| app.drop_item(2)))),
        (1500, Box::new(snap("g3-two-groups", &dir))),
        // a file added now starts a third group
        (100, Box::new(move |_| with_app(|app| app.stage(later)))),
        (1500, Box::new(snap("g4-three-groups", &dir))),
        // dragging a file on Home into the gutter between the first two cards
        // (a grid about 704 wide, three columns, 456 high)
        (100, Box::new(|_| with_app(|app| app.float_drag(0, (240.0, 200.0), (234.7, 456.0))))),
        (300, Box::new(snap("g4b-in-a-gutter", &dir))),
        (100, Box::new(|ui| {
            ui.set_drop_group(-1);
            ui.set_drop_bridge(-1.0);
        })),
        // more groups: four make two rows, five add a tall column, six fill
        // three columns, seven scroll
        (100, Box::new(move |_| with_app(|app| app.stage(folder)))),
        (1500, Box::new(snap("g7-four", &dir))),
        (100, Box::new(|_| with_app(|app| {
            app.show_drop(super::groups::Drop::New(9), 0.0);
            app.drop_item(0);
        }))),
        (1500, Box::new(snap("g8-five", &dir))),
        (100, Box::new(|_| with_app(|app| {
            app.show_drop(super::groups::Drop::New(9), 0.0);
            app.drop_item(1);
        }))),
        (1500, Box::new(snap("g9-six", &dir))),
        (100, Box::new(move |_| with_app(|app| app.stage(extra)))),
        (1500, Box::new(snap("g10-seven", &dir))),
        (100, Box::new(|ui| ui.set_scroll_x(10000.0))),
        (600, Box::new(snap("g11-scrolled", &dir))),
        (100, Box::new(|ui| ui.set_scroll_x(0.0))),
        // a batch that outgrows a half card takes its column's full height,
        // one that outgrows a column takes another
        (100, Box::new(move |_| with_app(|app| app.stage(six)))),
        (1500, Box::new(snap("g12-grown-down", &dir))),
        (100, Box::new(move |_| with_app(|app| app.stage(ten)))),
        (100, Box::new(|ui| ui.set_scroll_x(10000.0))),
        (1500, Box::new(snap("g13-grown-wide", &dir))),
        (100, Box::new(|ui| ui.set_scroll_x(0.0))),
        (100, Box::new(|_| with_app(|app| app.open_sheet_for(false)))),
        (700, Box::new(snap("g5-sheet-all-groups", &dir))),
        (100, Box::new(|ui| ui.invoke_cancel_sheet())),
        // everything back into the first group
        (300, Box::new(|_| with_app(|app| {
            for i in 0..30 {
                app.show_drop(super::groups::Drop::Join(0), 0.0);
                app.drop_item(i);
            }
        }))),
        (1500, Box::new(snap("g6-back-to-one", &dir))),
        (100, Box::new(|_| {
            let _ = slint::quit_event_loop();
        })),
    ];
    run_steps(steps);
}

fn make_samples(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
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

/// Writes a 32-bit top-down BMP (no image crate needed).
fn save_snapshot(ui: &AppWindow, path: &Path) {
    let Ok(buf) = ui.window().take_snapshot() else {
        eprintln!("snapshot failed: {}", path.display());
        return;
    };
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
