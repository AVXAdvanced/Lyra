//! The fonts in Settings > Appearance: what each is called in the settings
//! file, and the system's own monospaced one. Which font goes where is in
//! `ui/theme.slint`.

use slint::SharedString;

use super::Theme;

/// In the order of the choices in `ui/settings.slint`, which use the index.
const NAMES: [&str; 4] = ["lyra", "system", "atkinson", "opendyslexic"];

/// The index of the font with this name in the settings file.
pub fn index(name: &str) -> i32 {
    NAMES.iter().position(|n| *n == name).unwrap_or(0) as i32
}

pub fn name(index: i32) -> &'static str {
    usize::try_from(index).ok().and_then(|i| NAMES.get(i)).unwrap_or(&NAMES[0])
}

/// Has a window use the font.
pub fn apply(theme: &Theme, index: i32) {
    // only asked for once System is chosen: on Linux it takes a search
    theme.on_system_mono(system_mono);
    theme.set_font(index);
}

/// The system's monospaced font. Slint takes the name of a font, not a kind.
fn system_mono() -> SharedString {
    #[cfg(target_os = "macos")]
    return "Menlo".into();
    #[cfg(windows)]
    return "Consolas".into();
    #[cfg(target_os = "linux")]
    {
        use fontique::{Collection, CollectionOptions, GenericFamily};
        let mut fonts = Collection::new(CollectionOptions::default());
        let mono = fonts.generic_families(GenericFamily::Monospace).next();
        return mono.and_then(|id| fonts.family_name(id)).unwrap_or("IBM Plex Mono").into();
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    "IBM Plex Mono".into()
}

#[cfg(test)]
mod tests {
    use super::{NAMES, index, name};

    #[test]
    fn names() {
        for (i, n) in NAMES.iter().enumerate() {
            assert_eq!(index(n), i as i32);
            assert_eq!(name(i as i32), *n);
        }
        for unknown in ["", "1", "comic"] {
            assert_eq!(index(unknown), 0, "{unknown:?}");
        }
        assert_eq!(name(-1), "lyra");
        assert_eq!(name(99), "lyra");
    }
}
