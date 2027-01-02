//! User preferences, stored as `key=value` lines in the platform config dir.

use std::fs;
use std::path::PathBuf;

use slint::Color;

use super::{accent, font};

/// Fewest characters in a password for a new package or key file, unless the
/// limit is turned off. The note in `ui/settings.slint` mentions the number.
pub const MIN_PASSWORD: usize = 8;

#[derive(Debug, Clone)]
pub struct Settings {
    pub reduce_motion: bool,
    pub playable_strings: bool,
    pub clear_after: bool,
    pub reveal_after: bool,
    pub save_on_desktop: bool,
    pub extract_on_desktop: bool,
    /// Refuse passwords shorter than [`MIN_PASSWORD`].
    pub password_limit: bool,
    /// Look for updates without being asked: at startup, while Lyra is open
    /// and when the Updates page is opened.
    pub update_checks: bool,
    /// Also offer releases marked as pre-releases on GitHub.
    pub update_prereleases: bool,
    /// Keep the encrypted list of packages made with Lyra.
    pub keep_history: bool,
    /// Include the names of what went into each package.
    pub history_names: bool,
    /// 0 thirty days, 1 a year, 2 forever.
    pub history_keep: i32,
    /// 0 follows the system, 1 light, 2 dark.
    pub theme_mode: i32,
    /// Index into the accent list in `ui/theme.slint`.
    pub accent: i32,
    /// The custom accent, kept while another one is in use.
    pub custom_accent: Color,
    /// Index into the font list in `src/gui/font.rs`.
    pub font: i32,
    /// Show the Development settings page.
    pub dev_options: bool,
    /// A language folder in `lang/`, or empty to follow the system.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            playable_strings: true,
            clear_after: true,
            reveal_after: true,
            save_on_desktop: false,
            extract_on_desktop: false,
            password_limit: true,
            update_checks: true,
            update_prereleases: false,
            keep_history: true,
            history_names: true,
            history_keep: 2,
            theme_mode: 0,
            accent: 0,
            custom_accent: Color::from_rgb_u8(0xd6, 0xa5, 0x4e),
            font: 0,
            dev_options: false,
            language: String::new(),
        }
    }
}

impl Settings {
    /// Whether a password for a new package or key file is below the limit.
    pub fn password_too_short(&self, password: &str) -> bool {
        self.password_limit && password.chars().count() < MIN_PASSWORD
    }

    /// How long history entries are kept, in days. `None` is forever.
    pub fn history_days(&self) -> Option<i64> {
        match self.history_keep {
            0 => Some(30),
            1 => Some(365),
            _ => None,
        }
    }

    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("lyra").join("settings.conf"))
    }

    pub fn load() -> Self {
        Self::path().and_then(|p| fs::read_to_string(p).ok()).map(|text| Self::parse(&text)).unwrap_or_default()
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((key, raw)) = line.split_once('=') else { continue };
            let raw = raw.trim();
            let value = raw == "true";
            match key.trim() {
                "theme" => {
                    s.theme_mode = match raw {
                        "light" => 1,
                        "dark" => 2,
                        _ => 0,
                    }
                }
                "accent" => s.accent = accent::index(raw),
                "custom_accent" => s.custom_accent = accent::parse_hex(raw).unwrap_or(s.custom_accent),
                "font" => s.font = font::index(raw),
                "reduce_motion" => s.reduce_motion = value,
                "playable_strings" => s.playable_strings = value,
                "clear_after" => s.clear_after = value,
                "reveal_after" => s.reveal_after = value,
                "save_on_desktop" => s.save_on_desktop = value,
                "extract_on_desktop" => s.extract_on_desktop = value,
                // older files have `min_password`, a length, which is ignored
                "password_limit" => s.password_limit = raw != "false",
                // older files: 0 off, 1 on opening Updates (the default then), 2 at startup
                "update_checks" => s.update_checks = !matches!(raw, "false" | "0"),
                "update_prereleases" => s.update_prereleases = value,
                "history" => s.keep_history = value,
                "dev_options" => s.dev_options = value,
                // "system", or a code like "de"; unknown ones fall back to English
                "language" => s.language = if raw == "system" { String::new() } else { raw.to_string() },
                "history_names" => s.history_names = value,
                "history_keep" => {
                    s.history_keep = match raw {
                        "30d" => 0,
                        "1y" => 1,
                        _ => 2,
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        // the debug tour changes settings only for itself
        if super::tour_active() {
            return;
        }
        let Some(path) = Self::path() else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let theme = match self.theme_mode {
            1 => "light",
            2 => "dark",
            _ => "system",
        };
        let text = format!(
            "theme={theme}\naccent={}\ncustom_accent={}\nfont={}\nreduce_motion={}\nplayable_strings={}\nclear_after={}\nreveal_after={}\nsave_on_desktop={}\nextract_on_desktop={}\npassword_limit={}\nupdate_checks={}\nupdate_prereleases={}\nhistory={}\nhistory_names={}\nhistory_keep={}\ndev_options={}\nlanguage={}\n",
            accent::name(self.accent),
            accent::hex(self.custom_accent),
            font::name(self.font),
            self.reduce_motion,
            self.playable_strings,
            self.clear_after,
            self.reveal_after,
            self.save_on_desktop,
            self.extract_on_desktop,
            self.password_limit,
            self.update_checks,
            self.update_prereleases,
            self.keep_history,
            self.history_names,
            match self.history_keep {
                0 => "30d",
                1 => "1y",
                _ => "forever",
            },
            self.dev_options,
            if self.language.is_empty() { "system" } else { &self.language },
        );
        let _ = fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn reads_old_and_new_update_checks() {
        for (text, on) in [
            ("", true),
            ("update_checks=0", false),
            ("update_checks=1", true),
            ("update_checks=2", true),
            ("update_checks=true", true),
            ("update_checks=false", false),
        ] {
            assert_eq!(Settings::parse(text).update_checks, on, "{text:?}");
        }
    }

    #[test]
    fn password_limit_is_on_unless_turned_off() {
        // a length chosen in an older version doesn't carry over
        for text in ["", "min_password=4", "min_password=32", "password_limit=true", "password_limit=?"] {
            let s = Settings::parse(text);
            assert!(s.password_too_short("1234567"), "{text:?}");
            assert!(!s.password_too_short("12345678"), "{text:?}");
            // characters, not bytes
            assert!(s.password_too_short("ééééééé"), "{text:?}");
        }
        assert!(!Settings::parse("password_limit=false").password_too_short("1"));
    }
}
