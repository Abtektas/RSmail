//! Tauri commands: thin wrappers around `MailService`. Errors reach the
//! window as strings.

use crate::dto;
use crate::state::{AppState, Service};
use rsmail_core::service::{MailService, default_data_dir};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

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

#[tauri::command]
pub fn get_thread(state: State<'_, AppState>, thrid: String) -> CmdResult<dto::ThreadDetailDto> {
    Ok(svc(&state)?
        .get_thread(dto::parse_id(&thrid)?)
        .map_err(err)?
        .into())
}

/// Makes the body local (downloading it if needed) and reports what the
/// toolbar shows. The frame then loads `mail://localhost/msg/<id>.html`.
#[tauri::command]
pub async fn load_body(state: State<'_, AppState>, msgid: String) -> CmdResult<dto::BodyInfo> {
    let svc = svc(&state)?;
    let id = dto::parse_id(&msgid)?;
    if svc.cached_body(id).map_err(err)?.is_none() {
        svc.get_message_body(id).await.map_err(err)?;
    }
    let rendered = svc
        .render_message(id, false, false)
        .map_err(err)?
        .ok_or("body missing")?;
    Ok(dto::BodyInfo {
        remote_count: rendered.remote_count,
        spam: svc.in_spam(id).map_err(err)?,
    })
}

/// "Always show images" from this address or domain.
#[tauri::command]
pub fn allow_sender(state: State<'_, AppState>, sender: String) -> CmdResult<()> {
    let sender = sender.trim();
    if sender.is_empty() || sender.contains(char::is_whitespace) {
        return Err("bad sender".into());
    }
    svc(&state)?.allow_sender(sender).map_err(err)
}

/// Opens a link from a mail in the default browser or mail app. Only
/// `http`, `https` and `mailto`: the frame is untrusted.
#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> CmdResult<()> {
    if !link_allowed(&url) {
        return Err("link scheme not allowed".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}

fn link_allowed(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    url.len() <= 4096
        && !url.chars().any(char::is_control)
        && ["http://", "https://", "mailto:"]
            .iter()
            .any(|p| lower.starts_with(p))
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_link_allows_only_web_and_mail() {
        use super::link_allowed;
        assert!(link_allowed("https://dnb.no/x"));
        assert!(link_allowed("HTTP://a.no"));
        assert!(link_allowed("mailto:a@b.no"));
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mail://localhost/att/1/2",
            "smb://x/y",
            "https://a.no/\nx",
        ] {
            assert!(!link_allowed(bad), "{bad}");
        }
    }
}
