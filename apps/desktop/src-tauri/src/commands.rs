//! Tauri commands: thin wrappers around `MailService`. Errors reach the
//! window as strings.

use crate::dto;
use crate::logging;
use crate::notify::Target;
use crate::platform::macos::{sanitize_filename, set_quarantine};
use crate::platform::notifications;
use crate::settings::SettingsFile;
use crate::state::{AppState, Service};
use crate::summary;
use roligmail_core::mime::{Disposition, PartInfo};
use roligmail_core::service::{MailService, UndoToken, default_data_dir};
use roligmail_core::store::OutboxId;
use roligmail_core::{AuthError, CoreError};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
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

/// Browser sign-in; "missing-client-secret" when there is no client file, or
/// a code of [`sign_in_error`].
#[tauri::command]
pub async fn sign_in(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let secret = client_secret().ok_or_else(|| "missing-client-secret".to_owned())?;
    let svc = MailService::login(&default_data_dir().map_err(err)?, &secret)
        .await
        .map_err(sign_in_error)?;
    let email = svc.email().to_owned();
    state.start(&app, svc);
    Ok(email)
}

/// Which ways to sign in the window can offer.
#[tauri::command]
pub fn sign_in_ways(state: State<'_, AppState>) -> dto::SignInWays {
    dto::SignInWays {
        google: client_secret().is_some(),
        app_password: state
            .service()
            .is_some_and(|s| s.uses_app_password().unwrap_or(false)),
    }
}

/// Sign-in with an app password; may fail with a code of [`sign_in_error`].
#[tauri::command]
pub async fn sign_in_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    email: String,
    password: String,
) -> CmdResult<String> {
    let dir = default_data_dir().map_err(err)?;
    let svc = MailService::login_app_password(&dir, &email, &password)
        .await
        .map_err(|e| match e {
            CoreError::Auth(AuthError::Network(_)) => "offline".into(),
            e => sign_in_error(e),
        })?;
    let email = svc.email().to_owned();
    state.start(&app, svc);
    Ok(email)
}

/// Failures the window explains in its own words come back as a code.
fn sign_in_error(e: CoreError) -> String {
    match e {
        CoreError::Auth(AuthError::NotAnAddress) => "not-an-address".into(),
        CoreError::Auth(AuthError::NotAnAppPassword) => "not-an-app-password".into(),
        CoreError::Auth(AuthError::PasswordRejected) => "password-rejected".into(),
        CoreError::Auth(AuthError::OtherAccount(email)) => format!("other-account:{email}"),
        e => err(e),
    }
}

#[tauri::command]
pub fn health(state: State<'_, AppState>) -> CmdResult<dto::Health> {
    let mut h: dto::Health = svc(&state)?.health().map_err(err)?.into();
    h.sync_busy = state.sync_busy();
    h.problem = state.sync_problem().map(Into::into);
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

/// One keyset page of the thread list, newest first. Local only. With
/// `unread`, only conversations with unread mail, and those named in it.
#[tauri::command]
pub fn list_threads(
    state: State<'_, AppState>,
    view: dto::ViewName,
    cursor: Option<dto::Cursor>,
    limit: u32,
    unread: Option<Vec<String>>,
) -> CmdResult<Vec<dto::Thread>> {
    let after = cursor.map(TryInto::try_into).transpose()?;
    let (view, limit) = (view.into(), limit.min(1000));
    let svc = svc(&state)?;
    let rows = match unread {
        Some(keep) => {
            let keep = keep
                .iter()
                .map(|id| dto::parse_id(id))
                .collect::<CmdResult<Vec<_>>>()?;
            svc.list_unread_threads(view, &keep, after, limit)
        }
        None => svc.list_threads(view, after, limit),
    }
    .map_err(err)?;
    log_first_list();
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Logs once how long after process start the first list page was served
/// (acceptance: cold start < 1 s).
fn log_first_list() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(t) = crate::STARTED.get() {
            let ms = t.elapsed().as_millis() as u64;
            tracing::info!(ms, "first list page served");
        }
    });
}

#[tauri::command]
pub fn get_thread(state: State<'_, AppState>, thrid: String) -> CmdResult<dto::ThreadDetailDto> {
    Ok(svc(&state)?
        .get_thread(dto::parse_id(&thrid)?)
        .map_err(err)?
        .into())
}

/// Queues an action on the thread's messages in `scope`; the UI updates at
/// once. Returns the undo token (op ids as strings).
#[tauri::command]
pub fn act(
    state: State<'_, AppState>,
    thrid: String,
    scope: dto::ScopeName,
    action: dto::ActionName,
) -> CmdResult<Vec<String>> {
    let token = svc(&state)?
        .act(dto::parse_id(&thrid)?, scope.into(), action.into())
        .map_err(err)?;
    Ok(token.0.iter().map(i64::to_string).collect())
}

/// Puts a star on one message or takes it off.
#[tauri::command]
pub fn star(state: State<'_, AppState>, msgid: String, on: bool) -> CmdResult<()> {
    svc(&state)?.star(dto::parse_id(&msgid)?, on).map_err(err)
}

#[tauri::command]
pub fn undo(state: State<'_, AppState>, token: Vec<String>) -> CmdResult<()> {
    let ops = token
        .iter()
        .map(|s| s.parse().map_err(|_| format!("bad id {s:?}")))
        .collect::<CmdResult<Vec<i64>>>()?;
    svc(&state)?.undo(UndoToken(ops)).map_err(err)
}

/// Opening a thread marks its unread messages read.
#[tauri::command]
pub fn mark_read(state: State<'_, AppState>, thrid: String) -> CmdResult<()> {
    svc(&state)?.mark_read(dto::parse_id(&thrid)?).map_err(err)
}

/// Makes the body local (downloading it if needed) and reports what the
/// toolbar shows. The frame then loads `mail://localhost/msg/<id>.html`.
#[tauri::command]
pub async fn load_body(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    msgid: String,
) -> CmdResult<dto::BodyInfo> {
    let svc = svc(&state)?;
    let id = dto::parse_id(&msgid)?;
    let parsed = match svc.cached_body(id).map_err(err)? {
        Some(p) => p,
        None => svc.get_message_body(id).await.map_err(err)?,
    };
    let rendered = svc
        .render_message(id, false, false)
        .map_err(err)?
        .ok_or("body missing")?;
    let spam = svc.in_spam(id).map_err(err)?;
    Ok(dto::BodyInfo {
        summary_room: summary::room(&svc, id, &parsed, &settings.get()),
        remote_count: rendered.remote_count,
        spam,
        attachments: parsed
            .parts
            .iter()
            .filter(|p| is_attachment(p))
            .map(|p| dto::Attachment {
                idx: p.idx,
                name: part_name(p),
                mime: p.mime.clone(),
                size: p.size,
                risky: is_risky(&part_name(p)),
            })
            .collect(),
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
    use super::*;

    #[test]
    fn only_known_harmless_files_open_at_once() {
        for name in ["a.pdf", "Foto.JPG", "b.docx", "c.tar.zip"] {
            assert!(!is_risky(name), "{name}");
        }
        for ending in [
            "app",
            "dmg",
            "iso",
            "html",
            "svg",
            "docm",
            "vncloc",
            "mobileconfig",
            "pdf.command",
            "",
        ] {
            assert!(is_risky(&format!("a.{ending}")), "{ending}");
        }
        assert!(is_risky("pdf"));
    }

    #[test]
    fn webview_has_no_opener_permission() {
        // The webview must not open URLs around the link confirmation.
        assert!(!include_str!("../capabilities/default.json").contains("opener:"));
    }

    #[test]
    fn notification_settings_open_at_this_app() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let id = conf["identifier"].as_str().unwrap();
        assert!(super::NOTIFICATION_SETTINGS.ends_with(&format!("?id={id}")));
    }

    #[test]
    fn link_preview_is_off() {
        // A force click would load the link's page in a popover, unconfirmed.
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        for w in conf["app"]["windows"].as_array().unwrap() {
            assert_eq!(w["allowLinkPreview"], false);
        }
    }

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

/// Parts listed under a message: real attachments, not images the HTML
/// shows inline by `cid:`.
fn is_attachment(p: &PartInfo) -> bool {
    match p.disposition {
        Disposition::Attachment => true,
        _ => p.filename.is_some() && p.content_id.is_none(),
    }
}

fn part_name(p: &PartInfo) -> String {
    sanitize_filename(p.filename.as_deref().unwrap_or("attachment"))
}

/// Endings of files that only show something. A list of the dangerous ones
/// would never be complete: macOS and installed apps add more.
const PASSIVE: &[&str] = &[
    "aac", "avif", "bmp", "csv", "doc", "docx", "eml", "epub", "flac", "gif", "heic", "heif",
    "ics", "jpeg", "jpg", "key", "log", "m4a", "m4v", "md", "mov", "mp3", "mp4", "numbers", "odp",
    "ods", "odt", "ogg", "pages", "pdf", "png", "ppt", "pptx", "rtf", "tif", "tiff", "tsv", "txt",
    "vcf", "wav", "webp", "xls", "xlsx", "zip",
];

/// Whether a file of this name may do more than show something: run a
/// program, change a setting or open a website.
fn is_risky(name: &str) -> bool {
    let ending = name.rsplit_once('.').map(|(_, e)| e.trim().to_lowercase());
    !ending.is_some_and(|e| PASSIVE.contains(&e.as_str()))
}

/// Writes the part under the app cache (quarantined) and opens it: images
/// and PDFs in Quick Look, the rest with the default app. A risky one only
/// when the user `confirmed` it. Off the main thread: decoding and writing a
/// large file would freeze the window.
#[tauri::command(async)]
pub fn open_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    msgid: String,
    idx: u32,
    confirmed: bool,
) -> CmdResult<()> {
    let id = dto::parse_id(&msgid)?;
    let (info, bytes) = svc(&state)?.attachment(id, idx).map_err(err)?;
    if is_risky(&part_name(&info)) && !confirmed {
        return Err("This file needs a confirmation.".into());
    }
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(err)?
        .join("attachments")
        .join(format!("{id}-{idx}"));
    std::fs::create_dir_all(&dir).map_err(err)?;
    let path = dir.join(part_name(&info));
    std::fs::write(&path, bytes).map_err(err)?;
    set_quarantine(&path).map_err(err)?;
    if info.mime.starts_with("image/") || info.mime == "application/pdf" {
        std::process::Command::new("qlmanage")
            .arg("-p")
            .arg(&path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(err)?;
        Ok(())
    } else {
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(err)
    }
}

/// Save dialog, then write (quarantined). `None` when the user cancels.
#[tauri::command]
pub async fn save_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    msgid: String,
    idx: u32,
) -> CmdResult<Option<String>> {
    let id = dto::parse_id(&msgid)?;
    let (info, bytes) = svc(&state)?.attachment(id, idx).map_err(err)?;
    let Some(target) = app
        .dialog()
        .file()
        .set_file_name(part_name(&info))
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = target.into_path().map_err(err)?;
    std::fs::write(&path, bytes).map_err(err)?;
    set_quarantine(&path).map_err(err)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Local search only; never touches the network.
#[tauri::command]
pub fn search_local(state: State<'_, AppState>, q: String, limit: u32) -> CmdResult<Vec<dto::Hit>> {
    let hits = svc(&state)?.search_local(&q, limit.min(200)).map_err(err)?;
    Ok(hits.into_iter().map(Into::into).collect())
}

/// Extra hits from Gmail (`X-GM-RAW`), skipping threads already shown.
#[tauri::command]
pub async fn search_server(
    state: State<'_, AppState>,
    q: String,
    limit: u32,
    exclude: Vec<String>,
) -> CmdResult<Vec<dto::Hit>> {
    let exclude = exclude
        .iter()
        .map(|s| dto::parse_id(s))
        .collect::<Result<Vec<_>, _>>()?;
    let hits = svc(&state)?
        .search_server(&q, limit.min(200), &exclude)
        .await
        .map_err(err)?;
    Ok(hits.into_iter().map(Into::into).collect())
}

// ---- Compose ----

/// Saves the draft and returns it with its id and revision. The id is a new
/// one if the draft changed in Gmail since the window read it: both are kept.
#[tauri::command]
pub fn save_draft(state: State<'_, AppState>, draft: dto::DraftDto) -> CmdResult<dto::DraftDto> {
    let s = svc(&state)?;
    let saved = s.save_draft(draft.clone().try_into()?).map_err(err)?;
    // Not read back: Gmail's version could replace the row in between, and
    // the window would take its revision for this text.
    Ok(dto::DraftDto {
        id: Some(saved.id.0.to_string()),
        rev: saved.rev,
        ..draft
    })
}

/// The window has saved every open draft, as `save-now` asked.
#[tauri::command]
pub fn quit_ready() {
    crate::platform::quit::ready();
}

#[tauri::command]
pub fn get_draft(state: State<'_, AppState>, id: String) -> CmdResult<Option<dto::DraftDto>> {
    Ok(svc(&state)?
        .get_draft(dto::parse_draft_id(&id)?)
        .map_err(err)?
        .map(Into::into))
}

#[tauri::command]
pub fn list_drafts(state: State<'_, AppState>) -> CmdResult<Vec<dto::DraftSummaryDto>> {
    let s = svc(&state)?;
    s.list_drafts()
        .map_err(err)?
        .into_iter()
        .map(|d| {
            let sync = match d.id {
                Some(id) => s.draft_sync(id).map_err(err)?,
                None => Default::default(),
            };
            Ok((d, sync).into())
        })
        .collect()
}

/// The compose panel closed: the draft goes to Gmail now.
#[tauri::command]
pub fn draft_closed(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    svc(&state)?
        .draft_closed(dto::parse_draft_id(&id)?)
        .map_err(err)
}

/// The draft behind a message shown as a draft, if it was read already.
#[tauri::command]
pub fn draft_of_message(
    state: State<'_, AppState>,
    msgid: String,
) -> CmdResult<Option<dto::DraftDto>> {
    let s = svc(&state)?;
    let Some(id) = s.draft_of_message(dto::parse_id(&msgid)?).map_err(err)? else {
        return Ok(None);
    };
    Ok(s.get_draft(id).map_err(err)?.map(Into::into))
}

/// Stores an image pasted into the editor. The request body is the image
/// itself: JSON would make it several times larger.
#[tauri::command]
pub fn add_inline_image(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<dto::AttachmentDto> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected the image bytes".into());
    };
    Ok(svc(&state)?.add_inline_image(bytes).map_err(err)?.into())
}

#[tauri::command]
pub fn discard_draft(state: State<'_, AppState>, id: String, rev: i64) -> CmdResult<()> {
    svc(&state)?
        .discard_draft(dto::parse_draft_id(&id)?, rev)
        .map_err(err)
}

/// A reply draft, not saved yet. `tz_offset` is the window's UTC offset in
/// seconds, for the quote line.
#[tauri::command]
pub async fn new_reply(
    state: State<'_, AppState>,
    msgid: String,
    all: bool,
    tz_offset: i32,
) -> CmdResult<dto::DraftDto> {
    let s = svc(&state)?;
    Ok(s.new_reply(dto::parse_id(&msgid)?, all, tz_offset)
        .await
        .map_err(err)?
        .into())
}

#[tauri::command]
pub async fn new_forward(
    state: State<'_, AppState>,
    msgid: String,
    tz_offset: i32,
) -> CmdResult<dto::DraftDto> {
    let s = svc(&state)?;
    Ok(s.new_forward(dto::parse_id(&msgid)?, tz_offset)
        .await
        .map_err(err)?
        .into())
}

/// Reads files the user dropped on the window; only their paths cross the
/// bridge. Any other path is refused: the window must not be able to read
/// files the user did not hand over.
#[tauri::command]
pub fn attach_files(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> CmdResult<Vec<dto::AttachmentDto>> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if !state.all_dropped(&paths) {
        return Err("only files dropped on the window can be attached".into());
    }
    Ok(svc(&state)?
        .attach_files(paths)
        .map_err(err)?
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Opens the system file picker and attaches what the user chose. The
/// window gets no file-system permission of its own.
#[tauri::command]
pub async fn pick_attachments(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<Vec<dto::AttachmentDto>> {
    let Some(picked) = app.dialog().file().blocking_pick_files() else {
        return Ok(Vec::new());
    };
    let paths = picked
        .into_iter()
        .map(|f| f.into_path().map_err(err))
        .collect::<CmdResult<Vec<_>>>()?;
    Ok(svc(&state)?
        .attach_files(paths)
        .map_err(err)?
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Queues the draft; it goes out after the undo time. `rev` is the
/// revision the window shows; `again` says the user confirmed sending a
/// draft that was sent or deleted in Gmail. Returns the outbox id for
/// `cancel_send`, and the seconds it can be used.
#[tauri::command]
pub fn send(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    draft_id: String,
    rev: i64,
    again: bool,
) -> CmdResult<(String, i64)> {
    let undo_secs = settings.get().undo_secs();
    let out = svc(&state)?
        .send(dto::parse_draft_id(&draft_id)?, rev, again, undo_secs)
        .map_err(err)?;
    Ok((out.0.to_string(), undo_secs))
}

#[tauri::command]
pub fn cancel_send(state: State<'_, AppState>, outbox_id: String) -> CmdResult<bool> {
    let id = outbox_id
        .parse()
        .map_err(|_| format!("bad id {outbox_id:?}"))?;
    svc(&state)?.cancel_send(OutboxId(id)).map_err(err)
}

#[tauri::command]
pub fn address_suggestions(state: State<'_, AppState>, prefix: String) -> CmdResult<Vec<String>> {
    svc(&state)?.address_suggestions(&prefix, 8).map_err(err)
}

/// The thread the window shows now: its new mail needs no notification.
#[tauri::command]
pub fn thread_open(state: State<'_, AppState>, thrid: Option<String>) -> CmdResult<()> {
    let thrid = thrid.as_deref().map(dto::parse_id).transpose()?;
    state.set_open_thread(thrid);
    Ok(())
}

/// What the last click on a notification or on "Diagnostics" in the tray
/// opens; each click is handed out once.
/// A thread that no longer exists opens the Primary tab.
#[tauri::command]
pub fn take_target(state: State<'_, AppState>) -> CmdResult<Option<dto::Target>> {
    let svc = svc(&state)?;
    Ok(state.take_target().map(|target| match target {
        Target::Thread(id) if svc.get_thread(id).is_ok() => dto::Target::Thread {
            thrid: id.to_string(),
        },
        Target::Diagnostics => dto::Target::Diagnostics,
        _ => dto::Target::Primary,
    }))
}

/// Everything on the Diagnostics screen. Off the main thread: it waits for
/// macOS to report the notification permission.
#[tauri::command(async)]
pub fn diagnostics(state: State<'_, AppState>) -> CmdResult<dto::Diagnostics> {
    let svc = svc(&state)?;
    let history = state.sync_history();
    let problem = state.sync_problem();
    let mut health: dto::Health = svc.health().map_err(err)?.into();
    health.sync_busy = state.sync_busy();
    // The service only knows how old the last sync is; this process knows
    // the connection itself.
    health.connected = problem.is_none() && history.first().is_some_and(|e| e.health.connected);
    health.problem = problem.map(Into::into);
    Ok(dto::Diagnostics {
        health,
        history: history.into_iter().map(Into::into).collect(),
        actions: svc
            .unfinished()
            .map_err(err)?
            .into_iter()
            .map(Into::into)
            .collect(),
        notifications: notifications::permission().into(),
        version: roligmail_core::VERSION,
    })
}

#[tauri::command]
pub fn sync_now(state: State<'_, AppState>) -> CmdResult<()> {
    match state.wake() {
        true => Ok(()),
        false => Err("sync is not running".into()),
    }
}

/// Shows the newest log file in the Finder.
#[tauri::command]
pub fn show_log_file(app: AppHandle) -> CmdResult<()> {
    let file = logging::newest_file().ok_or("there is no log file")?;
    app.opener().reveal_item_in_dir(file).map_err(err)
}

/// Roligmail's page in System Settings > Notifications.
const NOTIFICATION_SETTINGS: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=io.github.abtektas.roligmail";

#[tauri::command]
pub fn open_notification_settings(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url(NOTIFICATION_SETTINGS, None::<&str>)
        .map_err(err)
}
