//! `settings.json` in the data directory: what the user chose in Settings and
//! in the tray menu.

use roligmail_core::lock::private_dir;
use roligmail_core::service::UNDO_SEND_SECS;
use roligmail_core::summary;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Manager;

pub const FILE: &str = "settings.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub notifications: bool,
    pub show_sender_and_subject: bool,
    pub notification_sound: bool,
    #[serde(deserialize_with = "known")]
    pub appearance: Appearance,
    #[serde(deserialize_with = "known")]
    pub translation: Translation,
    /// A summary over an open mail.
    pub summaries: bool,
    #[serde(deserialize_with = "known")]
    pub summary: Summary,
    /// Load remote images without asking, never in spam.
    pub always_show_images: bool,
    /// How long a sent mail can be taken back; read it with
    /// [`Settings::undo_secs`].
    #[serde(deserialize_with = "secs")]
    pub undo_send_secs: i64,
    /// The PKCS#11 library that reads the smart card; `None` looks for the
    /// one of OpenSC. It is code, so only a system dialog sets it.
    pub card_library: Option<String>,
    /// Ask GitHub once a day for a new version of Roligmail.
    pub look_for_updates: bool,
}

/// The same for a number.
fn secs<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_i64().unwrap_or(UNDO_SEND_SECS))
}

impl Settings {
    /// The file can hold any number; the worker needs a sensible one.
    pub fn undo_secs(&self) -> i64 {
        self.undo_send_secs.clamp(5, 30)
    }
}

/// How summaries are made, when they are on.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Summary {
    /// Only after a click in the mail.
    pub on_request: bool,
    /// Into the language mails are translated to.
    pub translate: bool,
    #[serde(flatten)]
    pub options: summary::Options,
}

/// A value from a newer version resets its own part, not the switches beside
/// it.
fn known<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Translation {
    /// A BCP 47 code; `None` follows the language of macOS.
    pub target: Option<String>,
    /// Languages the user does not want to be asked about.
    pub languages: BTreeMap<String, Choice>,
    /// For every other language; `None` asks.
    pub others: Option<Choice>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Always,
    Never,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    pub theme: Theme,
    pub density: Density,
    pub text_size: TextSize,
    pub mail_width: MailWidth,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    /// Follows macOS.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

/// How wide an opened mail gets.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum MailWidth {
    /// Lines that are easy to read: `--reading-width` in `theme.css`.
    #[default]
    Comfortable,
    /// All of the reading pane.
    Full,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TextSize {
    Small,
    #[default]
    Normal,
    Large,
}

impl Appearance {
    /// Shows the theme and the text size. The theme is the app's own, not a
    /// style of the page: the mail frames then follow it too.
    pub fn apply(self, app: &tauri::AppHandle) {
        app.set_theme(match self.theme {
            Theme::System => None,
            Theme::Light => Some(tauri::Theme::Light),
            Theme::Dark => Some(tauri::Theme::Dark),
        });
        let zoom = match self.text_size {
            TextSize::Small => 0.9,
            TextSize::Normal => 1.0,
            TextSize::Large => 1.15,
        };
        if let Some(window) = app.get_webview_window("main")
            && let Err(e) = window.set_zoom(zoom)
        {
            tracing::warn!(error = %e, "text size not applied");
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            notifications: true,
            show_sender_and_subject: true,
            notification_sound: true,
            appearance: Appearance::default(),
            translation: Translation::default(),
            summaries: true,
            summary: Summary::default(),
            always_show_images: false,
            undo_send_secs: UNDO_SEND_SECS,
            card_library: None,
            look_for_updates: true,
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
fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(settings)?)?;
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
        self.current.lock().unwrap().clone()
    }

    /// Applies `change` and writes the file. The change holds in memory
    /// even when the write fails.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let mut current = self.current.lock().unwrap();
        change(&mut current);
        match &self.path {
            Some(path) => save(path, &current),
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

    #[test]
    fn a_file_from_before_the_appearance_keeps_its_switches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"notifications":false}"#).unwrap();
        let s = load(&path);
        assert!(!s.notifications);
        assert_eq!(s.appearance, Appearance::default());
        assert!(s.summaries);
    }

    #[test]
    fn an_unknown_look_keeps_the_switches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(
            &path,
            r#"{"notifications":false,"appearance":{"theme":"sepia"}}"#,
        )
        .unwrap();
        let s = load(&path);
        assert!(!s.notifications);
        assert_eq!(s.appearance, Appearance::default());
    }

    #[test]
    fn a_look_saved_before_the_mail_width_is_kept() {
        let old = r#"{"appearance":{"theme":"dark","density":"compact","textSize":"large"}}"#;
        let look = serde_json::from_str::<Settings>(old).unwrap().appearance;
        assert_eq!(look.theme, Theme::Dark);
        assert_eq!(look.mail_width, MailWidth::Comfortable);
    }

    #[test]
    fn a_strange_undo_time_is_brought_into_range() {
        let secs = |undo_send_secs| {
            let s = Settings {
                undo_send_secs,
                ..Settings::default()
            };
            s.undo_secs()
        };
        assert_eq!([secs(-1), secs(20), secs(i64::MAX)], [5, 20, 30]);

        let odd = r#"{"summaries": false, "undoSendSecs": 7.5}"#;
        let odd: Settings = serde_json::from_str(odd).unwrap();
        assert!(!odd.summaries);
        assert_eq!(odd.undo_secs(), UNDO_SEND_SECS);
    }

    /// `api.ts` uses the same words.
    #[test]
    fn a_summary_has_the_names_the_window_uses() {
        assert_eq!(
            serde_json::to_value(Summary::default()).unwrap(),
            serde_json::json!({
                "onRequest": false, "translate": false, "length": "normal", "mails": "most"
            })
        );
        let read = r#"{"onRequest": true, "length": "long", "mails": "longest"}"#;
        let read: Summary = serde_json::from_str(read).unwrap();
        assert!(read.on_request && !read.translate);
        assert_eq!(read.options.length, summary::Length::Long);
        assert_eq!(read.options.mails, summary::Mails::Longest);
    }

    /// `api.ts` uses the same words.
    #[test]
    fn appearance_has_the_names_the_window_uses() {
        let a = Appearance {
            theme: Theme::Dark,
            density: Density::Compact,
            text_size: TextSize::Large,
            mail_width: MailWidth::Full,
        };
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            serde_json::json!({
                "theme": "dark", "density": "compact", "textSize": "large", "mailWidth": "full"
            })
        );
    }
}
