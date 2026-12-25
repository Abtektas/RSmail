//! What the Settings screen shows and changes. [`change`] is the one way to
//! change a setting, for the tray menu too, so both show the same.

use crate::autostart;
use crate::commands::{CmdResult, err, svc};
use crate::dto;
use crate::notify;
use crate::platform::notifications;
use crate::settings::{Appearance, Settings, SettingsFile, Summary, Translation};
use crate::state::AppState;
use crate::translation;
use crate::tray;
use crate::update;
use roligmail_core::accounts::AccountNo;
use roligmail_core::error::io_class;
use roligmail_core::service::default_data_dir;
use roligmail_core::summary::{self, Model};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// The settings to change; the others stay.
#[derive(Deserialize, Debug, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub notifications: Option<bool>,
    pub show_sender_and_subject: Option<bool>,
    pub notification_sound: Option<bool>,
    pub appearance: Option<Appearance>,
    pub translation: Option<Translation>,
    pub summaries: Option<bool>,
    pub summary: Option<Summary>,
    pub always_show_images: Option<bool>,
    pub undo_send_secs: Option<i64>,
    pub look_for_updates: Option<bool>,
}

fn set<T>(value: &mut T, new: Option<T>) {
    if let Some(new) = new {
        *value = new;
    }
}

impl Change {
    fn apply(self, s: &mut Settings) {
        set(&mut s.notifications, self.notifications);
        set(&mut s.show_sender_and_subject, self.show_sender_and_subject);
        set(&mut s.notification_sound, self.notification_sound);
        set(&mut s.appearance, self.appearance);
        set(&mut s.translation, self.translation);
        set(&mut s.summaries, self.summaries);
        set(&mut s.summary, self.summary);
        set(&mut s.always_show_images, self.always_show_images);
        set(&mut s.undo_send_secs, self.undo_send_secs);
        set(&mut s.look_for_updates, self.look_for_updates);
    }
}

/// Applies the change at once, also when it cannot be saved.
pub fn change(app: &AppHandle, change: Change) -> std::io::Result<()> {
    let file = app.state::<SettingsFile>();
    let before = file.get();
    let saved = file.update(|s| change.apply(s));
    let now = file.get();
    if now.appearance != before.appearance {
        now.appearance.apply(app);
    }
    if now.notifications && !before.notifications {
        notify::ask(app);
    }
    for svc in app.state::<AppState>().services() {
        svc.always_show_images(now.always_show_images);
    }
    tray::show_settings(app);
    let _ = app.emit("settings-changed", ());
    if let Err(e) = &saved {
        tracing::warn!(class = io_class(e), "settings not saved");
    }
    saved
}

#[tauri::command]
pub fn change_settings(app: AppHandle, change: Change) -> CmdResult<()> {
    self::change(&app, change).map_err(err)
}

/// What the screen needs of macOS. "Open at login" is a login item there,
/// not in `settings.json`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mac {
    login: bool,
    /// `false` outside an app bundle.
    login_possible: bool,
    language: String,
    version: &'static str,
    /// `false` in a build that does not look for new versions.
    updates: bool,
}

#[tauri::command]
pub fn settings(app: AppHandle, settings: State<'_, SettingsFile>) -> (Settings, Mac) {
    let mac = Mac {
        login: autostart::is_on(&app),
        login_possible: autostart::running_from_bundle(),
        language: translation::system_language(),
        version: roligmail_core::VERSION,
        updates: update::possible(),
    };
    (settings.get(), mac)
}

#[tauri::command]
pub fn set_open_at_login(app: AppHandle, on: bool) -> CmdResult<()> {
    let done = autostart::set(&app, on);
    tray::show_settings(&app);
    let _ = app.emit("settings-changed", ());
    done
}

/// Whether macOS lets notifications through. Waits for macOS.
#[tauri::command]
pub async fn notification_permission() -> CmdResult<dto::PermissionName> {
    spawn_blocking(|| notifications::permission().into())
        .await
        .map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelName {
    Ready,
    Off,
    Loading,
    Unsupported,
}

/// Whether Apple's model can make summaries now.
#[tauri::command]
pub async fn summary_model() -> CmdResult<ModelName> {
    let model = spawn_blocking(summary::model).await.map_err(err)?;
    Ok(match model {
        Model::Ready => ModelName::Ready,
        Model::Off => ModelName::Off,
        Model::Loading => ModelName::Loading,
        Model::Unsupported => ModelName::Unsupported,
    })
}

/// Apple Intelligence & Siri.
const MODEL_SETTINGS: &str = "x-apple.systempreferences:com.apple.Siri-Settings.extension";

#[tauri::command]
pub fn open_model_settings(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url(MODEL_SETTINGS, None::<&str>)
        .map_err(err)
}

/// The senders whose images always show.
#[tauri::command]
pub fn allowed_senders(state: State<'_, AppState>, account: AccountNo) -> CmdResult<Vec<String>> {
    svc(&state, account)?.allowed_senders().map_err(err)
}

#[tauri::command]
pub fn forget_sender(
    state: State<'_, AppState>,
    account: AccountNo,
    sender: String,
) -> CmdResult<()> {
    svc(&state, account)?.forget_sender(&sender).map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    messages: u64,
    /// Mails, attachments and the database.
    mail_bytes: u64,
    image_bytes: u64,
    summaries: u64,
    translations: u64,
}

#[tauri::command]
pub async fn storage(state: State<'_, AppState>, account: AccountNo) -> CmdResult<Storage> {
    let svc = svc(&state, account)?;
    let s = spawn_blocking(move || svc.storage())
        .await
        .map_err(err)?
        .map_err(err)?;
    Ok(Storage {
        messages: s.kept.messages,
        mail_bytes: s.mail_bytes + s.database_bytes,
        image_bytes: s.kept.image_bytes,
        summaries: s.kept.summaries,
        translations: s.kept.translations,
    })
}

/// What can be deleted here; each comes back when it is needed.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Kept {
    Images,
    Summaries,
    Translations,
}

#[tauri::command]
pub async fn clear_kept(
    state: State<'_, AppState>,
    account: AccountNo,
    what: Kept,
) -> CmdResult<()> {
    let svc = svc(&state, account)?;
    spawn_blocking(move || match what {
        Kept::Images => svc.clear_images(),
        Kept::Summaries => svc.clear_summaries(),
        Kept::Translations => svc.clear_translations(),
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Shows the folder with the mailbox in the Finder.
#[tauri::command]
pub fn show_data_folder(app: AppHandle) -> CmdResult<()> {
    let dir = default_data_dir().map_err(err)?;
    app.opener().reveal_item_in_dir(dir).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_leaves_the_other_settings_alone() {
        let mut s = Settings {
            notifications: false,
            ..Settings::default()
        };
        let change = r#"{"summary": {"onRequest": true}, "undoSendSecs": 20}"#;
        serde_json::from_str::<Change>(change)
            .unwrap()
            .apply(&mut s);
        assert!(!s.notifications && s.summary.on_request);
        assert_eq!(s.undo_secs(), 20);
        assert_eq!(s.appearance, Appearance::default());
    }

    #[test]
    fn an_unknown_setting_is_refused() {
        assert!(serde_json::from_str::<Change>(r#"{"sound": true}"#).is_err());
    }
}
