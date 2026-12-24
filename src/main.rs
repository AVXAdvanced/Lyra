// Don't open a console window next to the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod gui;

fn main() -> Result<(), slint::PlatformError> {
    // the updater starts Lyra for other things than its window (src/gui/rollback.rs)
    if gui::handle_args()? {
        return Ok(());
    }
    gui::run()
}
