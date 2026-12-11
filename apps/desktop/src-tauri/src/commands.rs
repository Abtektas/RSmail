//! Tauri commands: thin wrappers around `MailService`. Errors reach the
//! window as strings.

use crate::dto;
use crate::state::{AppState, Service};
use rsmail_core::service::{MailService, default_data_dir};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

pub type CmdResult<T> = Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn svc(state: &AppState) -> CmdResult<Arc<Service>> {
    state.service().ok_or_else(|| "signed-out".to_owned())
}

/// `~/.config/mailclient/client_secret.json`, shared with `mailctl`.
fn client_secret() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("HOME")?).join(".config/mailclient/client_secret.json");
    p.exists().then_some(p)
}

#[tauri::command]
pub fn account(state: State<'_, AppState>) -> Option<String> {
    state.service().map(|s| s.email().to_owned())
}

/// Browser sign-in; "missing-client-secret" when there is no client file.
#[tauri::command]
pub async fn sign_in(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let secret = client_secret().ok_or_else(|| "missing-client-secret".to_owned())?;
    let svc = MailService::login(&default_data_dir().map_err(err)?, &secret)
        .await
        .map_err(err)?;
    let email = svc.email().to_owned();
    state.start(&app, svc);
    Ok(email)
}

#[tauri::command]
pub fn health(state: State<'_, AppState>) -> CmdResult<dto::Health> {
    let mut h: dto::Health = svc(&state)?.health().map_err(err)?.into();
    h.sync_busy = state.sync_busy();
    Ok(h)
}

/// Unread conversations for the sidebar and the inbox tabs.
#[tauri::command]
pub fn unread_counts(state: State<'_, AppState>) -> CmdResult<dto::Counts> {
    let svc = svc(&state)?;
    let n = |v: dto::ViewName| svc.unread_threads(v.into()).map_err(err);
    Ok(dto::Counts {
        primary: n(dto::ViewName::Primary)?,
        promotions: n(dto::ViewName::Promotions)?,
        spam: n(dto::ViewName::Spam)?,
    })
}

/// One keyset page of the thread list, newest first. Local only.
#[tauri::command]
pub fn list_threads(
    state: State<'_, AppState>,
    view: dto::ViewName,
    cursor: Option<dto::Cursor>,
    limit: u32,
) -> CmdResult<Vec<dto::Thread>> {
    let after = cursor.map(TryInto::try_into).transpose()?;
    let rows = svc(&state)?
        .list_threads(view.into(), after, limit.min(1000))
        .map_err(err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}
