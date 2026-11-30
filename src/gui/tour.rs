//! Debug-only visual tour: `LYRA_TOUR=<dir> cargo run` walks the UI through
//! every state with sample files and saves a snapshot of each to `<dir>`.
//! Lets us review the design without clicking through it by hand.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use slint::ComponentHandle;

use super::{AppWindow, with_app};

type Step = (u64, Box<dyn FnOnce(&AppWindow)>);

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
    let pkg = package.clone();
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
        (100, Box::new(|ui| ui.set_tuning_open(true))),
        (900, Box::new(snap("11-tuning", &dir))),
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
