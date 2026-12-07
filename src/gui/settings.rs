//! User preferences, stored as `key=value` lines in the platform config dir.

use std::fs;
use std::path::PathBuf;

/// Slider bounds in the UI (`ui/settings.slint`), inclusive.
pub const MIN_PASSWORD_RANGE: (i32, i32) = (4, 32);
const DEFAULT_MIN_PASSWORD: i32 = 8;

#[derive(Debug, Clone)]
pub struct Settings {
    pub reduce_motion: bool,
    pub playable_strings: bool,
    pub clear_after: bool,
    pub reveal_after: bool,
    pub save_on_desktop: bool,
    pub extract_on_desktop: bool,
    /// Minimum characters for a new package's password.
    pub min_password: i32,
    /// When to look for updates without being asked: see `updates::AutoCheck`.
    pub update_checks: i32,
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
    /// Show the Development settings page.
    pub dev_options: bool,
    /// A language folder in `lang/`, or empty to follow the system.
    pub language: String,
    /// The staged pane: docked on the left rather than the right,
    pub pane_left: bool,
    /// how wide it's pulled out (logical pixels; 0 tucked away),
    pub pane_width: i32,
    /// whether it covers all of Home,
    pub pane_stretched: bool,
    /// and whether, tucked away, it pops out when files are staged. Off,
    /// Home has the names and buttons itself.
    pub pane_auto: bool,
}

/// The staged pane's width until it's pulled to another.
pub const DEFAULT_PANE_WIDTH: i32 = 320;

impl Default for Settings {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            playable_strings: true,
            clear_after: true,
            reveal_after: true,
            save_on_desktop: false,
            extract_on_desktop: false,
            min_password: DEFAULT_MIN_PASSWORD,
            update_checks: 1,
            update_prereleases: false,
            keep_history: true,
            history_names: true,
            history_keep: 2,
            theme_mode: 0,
            accent: 0,
            dev_options: false,
            language: String::new(),
            pane_left: false,
            pane_width: DEFAULT_PANE_WIDTH,
            pane_stretched: false,
            pane_auto: true,
        }
    }
}

impl Settings {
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
        let mut s = Self::default();
        let Some(text) = Self::path().and_then(|p| fs::read_to_string(p).ok()) else {
            return s;
        };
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
                "accent" => s.accent = raw.parse().unwrap_or(0),
                "reduce_motion" => s.reduce_motion = value,
                "playable_strings" => s.playable_strings = value,
                "clear_after" => s.clear_after = value,
                "reveal_after" => s.reveal_after = value,
                "save_on_desktop" => s.save_on_desktop = value,
                "extract_on_desktop" => s.extract_on_desktop = value,
                "min_password" => {
                    s.min_password = raw.parse().unwrap_or(DEFAULT_MIN_PASSWORD).clamp(MIN_PASSWORD_RANGE.0, MIN_PASSWORD_RANGE.1)
                }
                "update_checks" => s.update_checks = raw.parse().unwrap_or(1).clamp(0, 2),
                "update_prereleases" => s.update_prereleases = value,
                // older files: on meant "when Lyra starts"
                "auto_check_updates" if value => s.update_checks = 2,
                "history" => s.keep_history = value,
                "dev_options" => s.dev_options = value,
                // "system", or a code like "de"; unknown ones fall back to English
                "language" => s.language = if raw == "system" { String::new() } else { raw.to_string() },
                "history_names" => s.history_names = value,
                "pane_side" => s.pane_left = raw == "left",
                "pane_width" => s.pane_width = raw.parse().unwrap_or(DEFAULT_PANE_WIDTH).clamp(0, 100_000),
                "pane_stretched" => s.pane_stretched = value,
                "pane_auto" => s.pane_auto = value,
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
            "theme={theme}\naccent={}\nreduce_motion={}\nplayable_strings={}\nclear_after={}\nreveal_after={}\nsave_on_desktop={}\nextract_on_desktop={}\nmin_password={}\nupdate_checks={}\nupdate_prereleases={}\nhistory={}\nhistory_names={}\nhistory_keep={}\ndev_options={}\nlanguage={}\npane_side={}\npane_width={}\npane_stretched={}\npane_auto={}\n",
            self.accent,
            self.reduce_motion,
            self.playable_strings,
            self.clear_after,
            self.reveal_after,
            self.save_on_desktop,
            self.extract_on_desktop,
            self.min_password,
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
            if self.pane_left { "left" } else { "right" },
            self.pane_width,
            self.pane_stretched,
            self.pane_auto,
        );
        let _ = fs::write(path, text);
    }
}
