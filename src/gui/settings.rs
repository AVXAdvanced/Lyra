//! User preferences, stored as `key=value` lines in the platform config dir.

use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub reduce_motion: bool,
    pub reveal_after: bool,
    pub save_on_desktop: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { reduce_motion: false, reveal_after: true, save_on_desktop: false }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("lyra").join("settings.conf"))
    }

    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = Self::path().and_then(|p| fs::read_to_string(p).ok()) else {
            return s;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim() == "true";
            match key.trim() {
                "reduce_motion" => s.reduce_motion = value,
                "reveal_after" => s.reveal_after = value,
                "save_on_desktop" => s.save_on_desktop = value,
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
        let text = format!(
            "reduce_motion={}\nreveal_after={}\nsave_on_desktop={}\n",
            self.reduce_motion, self.reveal_after, self.save_on_desktop
        );
        let _ = fs::write(path, text);
    }
}
