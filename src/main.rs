// Don't open a console window next to the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod dlls;
mod gui;

fn main() -> Result<(), slint::PlatformError> {
    #[cfg(windows)]
    dlls::only_from_system();
    // the updater starts Lyra for other things than its window (src/gui/rollback.rs)
    if gui::handle_args()? {
        return Ok(());
    }
    gui::run()
}
