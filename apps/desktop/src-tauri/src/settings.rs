//! `settings.json` in the data directory: the switches of the tray menu.

use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const FILE: &str = "settings.json";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub notifications: bool,
    pub show_sender_and_subject: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            notifications: true,
            show_sender_and_subject: true,
        }
    }
}

/// A missing or broken file gives the defaults.
fn load(path: &Path) -> Settings {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes a new file and renames it over the old one, so a crash cannot
/// leave half a file.
fn save(path: &Path, settings: Settings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(&settings)?)?;
    file.sync_all()?;
    std::fs::rename(tmp, path)
}

/// The settings in use and where they are kept.
pub struct SettingsFile {
    /// `None` without a home directory: changes last until the app quits.
    path: Option<PathBuf>,
    current: Mutex<Settings>,
}

impl SettingsFile {
    pub fn open(path: Option<PathBuf>) -> Self {
        let current = Mutex::new(path.as_deref().map(load).unwrap_or_default());
        SettingsFile { path, current }
    }

    pub fn get(&self) -> Settings {
        *self.current.lock().unwrap()
    }

    /// Applies `change` and writes the file. The change holds in memory
    /// even when the write fails.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let mut current = self.current.lock().unwrap();
        change(&mut current);
        match &self.path {
            Some(path) => save(path, *current),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let s = SettingsFile::open(Some(dir.path().join(FILE))).get();
        assert!(s.notifications && s.show_sender_and_subject);
    }

    #[test]
    fn broken_file_gives_the_defaults_and_is_rewritten_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, "{not json").unwrap();
        let file = SettingsFile::open(Some(path.clone()));
        assert_eq!(file.get(), Settings::default());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
        file.update(|s| s.notifications = false).unwrap();
        assert!(!load(&path).notifications);
    }

    #[test]
    fn settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        // The data directory may not exist yet.
        let path = dir.path().join("data").join(FILE);
        SettingsFile::open(Some(path.clone()))
            .update(|s| s.show_sender_and_subject = false)
            .unwrap();
        let s = SettingsFile::open(Some(path.clone())).get();
        assert!(s.notifications && !s.show_sender_and_subject);
        assert!(!path.with_extension("json.tmp").exists());
    }
}
