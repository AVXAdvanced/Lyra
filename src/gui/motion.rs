//! Settings > Appearance > Animations, for what Slint moves by itself: smooth
//! scrolling, and the blinking cursor in text fields. Lyra's own animations
//! look at `Theme.reduce-motion` in the `.slint` files.

use i_slint_core::{MotionPreference, with_existing_context};

/// Holds everything still if that's the setting. Otherwise what the system
/// asks for stays as it is.
pub fn apply(reduced: bool) {
    if reduced {
        prefer(MotionPreference::Reduced);
    }
    steady_cursor(reduced);
}

/// The setting was changed.
pub fn switch(reduced: bool) {
    prefer(if reduced { MotionPreference::Reduced } else { MotionPreference::NoPreference });
    steady_cursor(reduced);
}

fn prefer(preference: MotionPreference) {
    // fails only before there's a window, and then nothing moves
    let _ = with_existing_context(|slint| slint.set_motion_preference(preference));
}

/// Slint reads how fast the cursor blinks from the user defaults, where a
/// negative number means never. This only sets it for Lyra.
#[cfg(target_os = "macos")]
fn steady_cursor(steady: bool) {
    use objc2_foundation::{NSString, NSUserDefaults};
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("NSTextInsertionPointBlinkPeriod");
    if steady {
        defaults.setInteger_forKey(-1, &key);
    } else {
        defaults.removeObjectForKey(&key);
    }
}

/// Elsewhere it's a setting of the whole system, which isn't Lyra's to change.
#[cfg(not(target_os = "macos"))]
fn steady_cursor(_steady: bool) {}
