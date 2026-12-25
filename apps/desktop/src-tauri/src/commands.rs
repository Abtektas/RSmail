//! Tauri commands: thin wrappers around `MailService`. Errors reach the
//! window as strings.

use crate::dto::{self, MailId, RowId};
use crate::logging;
use crate::notify::{self, Target};
use crate::platform::files::sanitize_filename;
use crate::platform::notifications;
use crate::platform::system::set_quarantine;
use crate::settings::SettingsFile;
use crate::smime;
use crate::state::{AppState, Service};
use crate::{summary, tray};
use roligmail_core::accounts::{self, AccountNo, InAccount};
use roligmail_core::auth::KeychainStore;
use roligmail_core::compose::DraftId;
use roligmail_core::lock::private_dir;
use roligmail_core::mime::{Disposition, PartInfo};
use roligmail_core::service::{MailService, MicrosoftClient, UndoToken};
use roligmail_core::store::OutboxId;
use roligmail_core::{AuthError, CoreError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

pub type CmdResult<T> = Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn svc(state: &AppState, account: AccountNo) -> CmdResult<Arc<Service>> {
    state
        .service(account)
        .ok_or_else(|| "signed-out".to_owned())
}

/// The service that holds `id`, and the id as that service knows it.
pub fn of<T>(state: &AppState, id: InAccount<T>) -> CmdResult<(Arc<Service>, T)> {
    Ok((svc(state, id.account)?, id.id))
}

/// `~/.config/mailclient/client_secret.json`, shared with `mailctl`.
fn client_secret() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("HOME")?).join(".config/mailclient/client_secret.json");
    p.exists().then_some(p)
}

/// Every account on this Mac, in order.
#[tauri::command(async)]
pub fn accounts(state: State<'_, AppState>) -> Vec<dto::Account> {
    let account = |(number, email)| dto::Account {
        number,
        email,
        open: state.service(number).is_some(),
    };
    let all = accounts::list(state.data_dir());
    all.into_iter().map(account).collect()
}

fn account_of(svc: &Service) -> dto::Account {
    dto::Account {
        number: svc.number(),
        email: svc.email().to_owned(),
        open: true,
    }
}

/// Browser sign-in; "missing-client-secret" when there is no client file, or
/// a code of [`sign_in_error`]. An address that is not on this Mac yet
/// becomes a new account; with `account`, only the address of that one will do.
#[tauri::command]
pub async fn sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
    account: Option<AccountNo>,
) -> CmdResult<dto::Account> {
    let secret = client_secret().ok_or_else(|| "missing-client-secret".to_owned())?;
    let svc = MailService::login(state.data_dir(), account, &secret)
        .await
        .map_err(sign_in_error)?;
    let account = account_of(&svc);
    state.start(&app, svc);
    Ok(account)
}

/// Which ways to sign in the window can offer, for `account` or a new one.
#[tauri::command]
pub fn sign_in_ways(state: State<'_, AppState>, account: Option<AccountNo>) -> dto::SignInWays {
    let svc = account.and_then(|a| state.service(a));
    let svc = svc.as_ref();
    dto::SignInWays {
        google: client_secret().is_some(),
        app_password: svc.is_some_and(|s| s.uses_app_password().unwrap_or(false)),
        microsoft: svc
            .and_then(|s| s.microsoft_client().ok().flatten())
            .map(|c| dto::MicrosoftClient {
                client: c.id,
                tenant: c.tenant.unwrap_or_default(),
            }),
    }
}

/// Browser sign-in at Microsoft with the app registration `client`; may fail
/// with a code of [`sign_in_error`]. An empty `tenant`: any organisation.
/// `account` is as for [`sign_in`].
#[tauri::command]
pub async fn sign_in_microsoft(
    app: AppHandle,
    state: State<'_, AppState>,
    account: Option<AccountNo>,
    client: String,
    tenant: String,
) -> CmdResult<dto::Account> {
    let tenant = Some(tenant.trim().to_owned()).filter(|t| !t.is_empty());
    let client = MicrosoftClient { id: client, tenant };
    let svc = MailService::login_microsoft(state.data_dir(), account, &client)
        .await
        .map_err(|e| match e {
            CoreError::Parse(_) => "not-an-entra-id".into(),
            CoreError::Auth(AuthError::Network(_)) => "microsoft-offline".into(),
            e => sign_in_error(e),
        })?;
    let account = account_of(&svc);
    state.start(&app, svc);
    Ok(account)
}

/// Sign-in with an app password; may fail with a code of [`sign_in_error`].
/// `account` is as for [`sign_in`].
#[tauri::command]
pub async fn sign_in_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    account: Option<AccountNo>,
    email: String,
    password: String,
) -> CmdResult<dto::Account> {
    let svc = MailService::login_app_password(state.data_dir(), account, &email, &password)
        .await
        .map_err(|e| match e {
            CoreError::Auth(AuthError::Network(_)) => "offline".into(),
            e => sign_in_error(e),
        })?;
    let account = account_of(&svc);
    state.start(&app, svc);
    Ok(account)
}

/// What removing `account` would lose, for the question before it.
#[tauri::command(async)]
pub fn unsent(state: State<'_, AppState>, account: AccountNo) -> CmdResult<dto::Unsent> {
    let left = accounts::unsent(state.data_dir(), account).map_err(err)?;
    Ok(dto::Unsent {
        drafts: left.drafts,
        sends: left.sends,
        actions: left.actions,
    })
}

/// Removes `account` from this Mac: its sign-in, its mail and what was opened
/// from it. The mail stays in Gmail. The window has asked the user. May fail
/// with "sync-busy", or with "not-deleted" when the account is gone but not
/// all of its files are.
#[tauri::command]
pub async fn remove_account(
    app: AppHandle,
    state: State<'_, AppState>,
    account: AccountNo,
) -> CmdResult<()> {
    let secrets = Arc::new(KeychainStore::new().map_err(err)?);
    let was_open = state.service(account).is_some();
    let removed = state.remove(account, secrets).await;
    if let Err(e) = &removed {
        tracing::warn!(class = e.class(), %account, "account not removed");
        if accounts::numbers(state.data_dir()).contains(&account) {
            // Still whole: it goes on as before.
            if was_open {
                let svc = MailService::open_account(state.data_dir(), account).map_err(err)?;
                state.start(&app, svc);
            }
            return Err(match e {
                CoreError::SyncBusy => "sync-busy".into(),
                e => err(e),
            });
        }
    }
    notify::withdraw_all(account);
    tray::refresh(&app);
    if let Ok(cache) = app.path().app_cache_dir() {
        delete_opened(&cache.join(OPENED), account);
    }
    tracing::info!(%account, "account removed");
    removed.map_err(|_| "not-deleted".into())
}

/// In the app cache: the attachments that were opened, each in a folder
/// `<message id>-<part>`.
const OPENED: &str = "attachments";

/// Deletes the opened attachments of `account`.
fn delete_opened(folder: &Path, account: AccountNo) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| opened_from(name) == Some(account))
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The account of a folder in [`OPENED`]. Versions with one account wrote no
/// number.
fn opened_from(name: &str) -> Option<AccountNo> {
    let (msgid, _) = name.rsplit_once('-')?;
    match msgid.parse::<MailId>() {
        Ok(id) => Some(id.account),
        Err(_) => msgid.parse::<u64>().ok().map(|_| AccountNo::FIRST),
    }
}

/// Failures the window explains in its own words come back as a code.
fn sign_in_error(e: CoreError) -> String {
    match e {
        CoreError::Auth(AuthError::NotAnAddress) => "not-an-address".into(),
        CoreError::Auth(AuthError::NotAnAppPassword) => "not-an-app-password".into(),
        CoreError::Auth(AuthError::PasswordRejected) => "password-rejected".into(),
        CoreError::Auth(AuthError::OtherAccount(email)) => format!("other-account:{email}"),
        CoreError::Auth(AuthError::OtherProvider(_)) => "other-provider".into(),
        CoreError::Auth(AuthError::NeedsAdmin(code)) => format!("needs-admin:{code}"),
        e => err(e),
    }
}

#[tauri::command]
pub fn health(state: State<'_, AppState>, account: AccountNo) -> CmdResult<dto::Health> {
    let mut h: dto::Health = svc(&state, account)?.health().map_err(err)?.into();
    let sync = state.sync(account);
    h.sync_busy = sync.busy();
    h.problem = sync.problem().map(Into::into);
    Ok(h)
}

/// Unread conversations for the sidebar and the inbox tabs.
#[tauri::command]
pub fn unread_counts(state: State<'_, AppState>, account: AccountNo) -> CmdResult<dto::Counts> {
    let svc = svc(&state, account)?;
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
    account: AccountNo,
    view: dto::ViewName,
    cursor: Option<dto::Cursor>,
    limit: u32,
    unread: Option<Vec<MailId>>,
) -> CmdResult<Vec<dto::Thread>> {
    let after = cursor.map(|c| c.of(account)).transpose()?;
    let (view, limit) = (view.into(), limit.min(1000));
    let svc = svc(&state, account)?;
    let rows = match unread {
        Some(keep) => svc.list_unread_threads(view, &dto::bare(account, keep)?, after, limit),
        None => svc.list_threads(view, after, limit),
    }
    .map_err(err)?;
    log_first_list();
    let row = |t| dto::Thread::new(account, t);
    Ok(rows.into_iter().map(row).collect())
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
pub fn get_thread(state: State<'_, AppState>, thrid: MailId) -> CmdResult<dto::ThreadDetailDto> {
    let (svc, id) = of(&state, thrid)?;
    let thread = svc.get_thread(id).map_err(err)?;
    Ok(dto::ThreadDetailDto::new(thrid.account, thread))
}

/// Queues an action on the thread's messages in `scope`; the UI updates at
/// once. Returns the undo token (op ids).
#[tauri::command]
pub fn act(
    state: State<'_, AppState>,
    thrid: MailId,
    scope: dto::ScopeName,
    action: dto::ActionName,
) -> CmdResult<Vec<RowId>> {
    let (svc, id) = of(&state, thrid)?;
    let UndoToken(ops) = svc.act(id, scope.into(), action.into()).map_err(err)?;
    let op = |id| InAccount::new(thrid.account, id);
    Ok(ops.into_iter().map(op).collect())
}

/// Puts a star on one message or takes it off.
#[tauri::command]
pub fn star(state: State<'_, AppState>, msgid: MailId, on: bool) -> CmdResult<()> {
    let (svc, id) = of(&state, msgid)?;
    svc.star(id, on).map_err(err)
}

/// Nothing is undone when the token mixes accounts: no action gives such one.
#[tauri::command]
pub fn undo(state: State<'_, AppState>, token: Vec<RowId>) -> CmdResult<()> {
    let Some(account) = token.first().map(|op| op.account) else {
        return Ok(());
    };
    let ops = dto::bare(account, token)?;
    svc(&state, account)?.undo(UndoToken(ops)).map_err(err)
}

/// Opening a thread marks its unread messages read.
#[tauri::command]
pub fn mark_read(state: State<'_, AppState>, thrid: MailId) -> CmdResult<()> {
    let (svc, id) = of(&state, thrid)?;
    svc.mark_read(id).map_err(err)
}

/// Makes the body local (downloading it if needed) and reports what the
/// toolbar shows. The frame then loads `mail://localhost/msg/<msgid>.html`.
#[tauri::command]
pub async fn load_body(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    msgid: MailId,
) -> CmdResult<dto::BodyInfo> {
    let (svc, id) = of(&state, msgid)?;
    let parsed = match svc.cached_body(id).map_err(err)? {
        Some(p) => p,
        None => svc.get_message_body(id).await.map_err(err)?,
    };
    let rendered = svc
        .render_message(id, false, false)
        .map_err(err)?
        .ok_or("body missing")?;
    let spam = svc.in_spam(id).map_err(err)?;
    let security = svc.security(id).map_err(err)?;
    let signed = security.as_ref().is_some_and(|s| s.signature.is_some());
    Ok(dto::BodyInfo {
        summary_room: summary::room(&svc, id, &parsed, &settings.get()),
        remote_count: rendered.remote_count,
        spam,
        attachments: parsed
            .parts
            .iter()
            .filter(|p| is_attachment(p))
            // The window says what the signature is worth.
            .filter(|p| !signed || !p.mime.ends_with("pkcs7-signature"))
            .map(|p| dto::Attachment {
                idx: p.idx,
                name: part_name(p),
                mime: p.mime.clone(),
                size: p.size,
                risky: is_risky(&part_name(p)),
            })
            .collect(),
        security: security.map(Into::into),
    })
}

/// "Always show images" from this address or domain, in the account of the
/// mail `msgid`.
#[tauri::command]
pub fn allow_sender(state: State<'_, AppState>, msgid: MailId, sender: String) -> CmdResult<()> {
    let sender = sender.trim();
    if sender.is_empty() || sender.contains(char::is_whitespace) {
        return Err("bad sender".into());
    }
    svc(&state, msgid.account)?
        .allow_sender(sender)
        .map_err(err)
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
    fn opened_files_go_with_their_account() {
        let dir = tempfile::tempdir().unwrap();
        // The third is from a version with one account only.
        for name in ["1-77-0", "2-77-0", "77-0", "12-77-0", "other"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::fs::write(dir.path().join(name).join("a.pdf"), "x").unwrap();
        }
        let left = || {
            let mut names: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        delete_opened(dir.path(), AccountNo::new(2).unwrap());
        assert_eq!(left(), ["1-77-0", "12-77-0", "77-0", "other"]);
        delete_opened(dir.path(), AccountNo::FIRST);
        assert_eq!(left(), ["12-77-0", "other"]);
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

pub fn attachment(state: &AppState, msgid: MailId, idx: u32) -> CmdResult<(PartInfo, Vec<u8>)> {
    let (svc, id) = of(state, msgid)?;
    svc.attachment(id, idx).map_err(err)
}

/// Writes the part under the app cache (quarantined) and opens it: images
/// and PDFs in Quick Look of macOS, the rest with the default app. A risky one only
/// when the user `confirmed` it. Off the main thread: decoding and writing a
/// large file would freeze the window.
#[tauri::command(async)]
pub fn open_attachment(
    app: AppHandle,
    state: State<'_, AppState>,
    msgid: MailId,
    idx: u32,
    confirmed: bool,
) -> CmdResult<()> {
    let (info, bytes) = attachment(&state, msgid, idx)?;
    if is_risky(&part_name(&info)) && !confirmed {
        return Err("This file needs a confirmation.".into());
    }
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(err)?
        .join(OPENED)
        .join(format!("{msgid}-{idx}"));
    // The cache folder of Linux can be open to other users.
    private_dir(&dir).map_err(err)?;
    let path = dir.join(part_name(&info));
    std::fs::write(&path, bytes).map_err(err)?;
    set_quarantine(&path).map_err(err)?;
    let looks = info.mime.starts_with("image/") || info.mime == "application/pdf";
    if cfg!(target_os = "macos") && looks {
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
    msgid: MailId,
    idx: u32,
) -> CmdResult<Option<String>> {
    let (info, bytes) = attachment(&state, msgid, idx)?;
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
pub fn search_local(
    state: State<'_, AppState>,
    account: AccountNo,
    q: String,
    limit: u32,
) -> CmdResult<Vec<dto::Hit>> {
    let svc = svc(&state, account)?;
    let hits = svc.search_local(&q, limit.min(200)).map_err(err)?;
    let hit = |h| dto::Hit::new(account, h);
    Ok(hits.into_iter().map(hit).collect())
}

/// Extra hits from Gmail (`X-GM-RAW`), skipping threads already shown.
#[tauri::command]
pub async fn search_server(
    state: State<'_, AppState>,
    account: AccountNo,
    q: String,
    limit: u32,
    exclude: Vec<MailId>,
) -> CmdResult<Vec<dto::Hit>> {
    let exclude = dto::bare(account, exclude)?;
    let hits = svc(&state, account)?
        .search_server(&q, limit.min(200), &exclude)
        .await
        .map_err(err)?;
    let hit = |h| dto::Hit::new(account, h);
    Ok(hits.into_iter().map(hit).collect())
}

// ---- Compose ----

/// Saves the draft and returns it with its id and revision. The id is a new
/// one if the draft changed in Gmail since the window read it: both are kept.
#[tauri::command]
pub fn save_draft(state: State<'_, AppState>, draft: dto::DraftDto) -> CmdResult<dto::DraftDto> {
    let s = svc(&state, draft.account)?;
    let saved = s.save_draft(draft.clone().try_into()?).map_err(err)?;
    // Not read back: Gmail's version could replace the row in between, and
    // the window would take its revision for this text.
    Ok(dto::DraftDto {
        id: Some(InAccount::new(draft.account, saved.id.0)),
        rev: saved.rev,
        ..draft
    })
}

/// Moves a saved draft to the account `to`, which then sends it. `rev` is the
/// revision the window shows. After an error the draft is where it was.
#[tauri::command(async)]
pub fn move_draft(
    state: State<'_, AppState>,
    id: RowId,
    rev: i64,
    to: AccountNo,
) -> CmdResult<dto::DraftDto> {
    if id.account == to {
        return Err("the draft is in this account already".into());
    }
    let (from, draft) = of(&state, id)?;
    let moved = from
        .move_draft(DraftId(draft), rev, &*svc(&state, to)?)
        .map_err(err)?;
    Ok(dto::DraftDto::new(to, moved))
}

/// The window has saved every open draft, as `save-now` asked.
#[tauri::command]
pub fn quit_ready() {
    crate::platform::quit::ready();
}

#[tauri::command]
pub fn get_draft(state: State<'_, AppState>, id: RowId) -> CmdResult<Option<dto::DraftDto>> {
    let (svc, draft) = of(&state, id)?;
    let draft = svc.get_draft(DraftId(draft)).map_err(err)?;
    Ok(draft.map(|d| dto::DraftDto::new(id.account, d)))
}

#[tauri::command]
pub fn list_drafts(
    state: State<'_, AppState>,
    account: AccountNo,
) -> CmdResult<Vec<dto::DraftSummaryDto>> {
    let s = svc(&state, account)?;
    s.list_drafts()
        .map_err(err)?
        .into_iter()
        .map(|d| {
            let sync = match d.id {
                Some(id) => s.draft_sync(id).map_err(err)?,
                None => Default::default(),
            };
            Ok(dto::DraftSummaryDto::new(account, d, sync))
        })
        .collect()
}

/// The compose panel closed: the draft goes to Gmail now.
#[tauri::command]
pub fn draft_closed(state: State<'_, AppState>, id: RowId) -> CmdResult<()> {
    let (svc, id) = of(&state, id)?;
    svc.draft_closed(DraftId(id)).map_err(err)
}

/// The draft behind a message shown as a draft, if it was read already.
#[tauri::command]
pub fn draft_of_message(
    state: State<'_, AppState>,
    msgid: MailId,
) -> CmdResult<Option<dto::DraftDto>> {
    let (s, id) = of(&state, msgid)?;
    let Some(id) = s.draft_of_message(id).map_err(err)? else {
        return Ok(None);
    };
    let draft = s.get_draft(id).map_err(err)?;
    Ok(draft.map(|d| dto::DraftDto::new(msgid.account, d)))
}

/// Stores an image pasted into the editor. The request body is the image
/// itself: JSON would make it several times larger. So the account of the
/// draft is in the header `account`.
#[tauri::command]
pub fn add_inline_image(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> CmdResult<dto::AttachmentDto> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected the image bytes".into());
    };
    let account = header_account(request.headers()).ok_or("expected the account")?;
    Ok(svc(&state, account)?
        .add_inline_image(bytes)
        .map_err(err)?
        .into())
}

fn header_account(headers: &tauri::http::HeaderMap) -> Option<AccountNo> {
    AccountNo::new(headers.get("account")?.to_str().ok()?.parse().ok()?)
}

#[tauri::command]
pub fn discard_draft(state: State<'_, AppState>, id: RowId, rev: i64) -> CmdResult<()> {
    let (svc, id) = of(&state, id)?;
    svc.discard_draft(DraftId(id), rev).map_err(err)
}

/// A reply draft, not saved yet. `tz_offset` is the window's UTC offset in
/// seconds, for the quote line.
#[tauri::command]
pub async fn new_reply(
    state: State<'_, AppState>,
    msgid: MailId,
    all: bool,
    tz_offset: i32,
) -> CmdResult<dto::DraftDto> {
    let (s, id) = of(&state, msgid)?;
    let draft = s.new_reply(id, all, tz_offset).await.map_err(err)?;
    Ok(dto::DraftDto::new(msgid.account, draft))
}

#[tauri::command]
pub async fn new_forward(
    state: State<'_, AppState>,
    msgid: MailId,
    tz_offset: i32,
) -> CmdResult<dto::DraftDto> {
    let (s, id) = of(&state, msgid)?;
    let draft = s.new_forward(id, tz_offset).await.map_err(err)?;
    Ok(dto::DraftDto::new(msgid.account, draft))
}

/// Reads files the user dropped on the window; only their paths cross the
/// bridge. Any other path is refused: the window must not be able to read
/// files the user did not hand over. The copies are kept in `account`, where
/// the draft is.
#[tauri::command]
pub fn attach_files(
    state: State<'_, AppState>,
    account: AccountNo,
    paths: Vec<String>,
) -> CmdResult<Vec<dto::AttachmentDto>> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    if !state.all_dropped(&paths) {
        return Err("only files dropped on the window can be attached".into());
    }
    Ok(svc(&state, account)?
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
    account: AccountNo,
) -> CmdResult<Vec<dto::AttachmentDto>> {
    let Some(picked) = app.dialog().file().blocking_pick_files() else {
        return Ok(Vec::new());
    };
    let paths = picked
        .into_iter()
        .map(|f| f.into_path().map_err(err))
        .collect::<CmdResult<Vec<_>>>()?;
    Ok(svc(&state, account)?
        .attach_files(paths)
        .map_err(err)?
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Queues the draft; it goes out after the undo time. `rev` is the
/// revision the window shows; `again` says the user confirmed sending a
/// draft that was sent or deleted in Gmail. Returns the outbox id for
/// `cancel_send`, and the seconds it can be used. `key` unlocks the card for
/// a mail to be signed.
#[tauri::command]
pub async fn send(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    draft_id: RowId,
    rev: i64,
    again: bool,
    key: smime::Key,
) -> CmdResult<(RowId, i64)> {
    let undo_secs = settings.get().undo_secs();
    let (svc, id) = of(&state, draft_id)?;
    let id = DraftId(id);
    let draft = svc.get_draft(id).map_err(err)?;
    let out = if draft.is_some_and(|d| d.sign || d.encrypt) {
        smime::with_card(&state, &settings, key, move |k| {
            svc.send_with(id, rev, again, undo_secs, Some(k))
        })
        .await?
    } else {
        svc.send(id, rev, again, undo_secs)
            .map_err(smime::failure)?
    };
    Ok((InAccount::new(draft_id.account, out.0), undo_secs))
}

#[tauri::command]
pub fn cancel_send(state: State<'_, AppState>, outbox_id: RowId) -> CmdResult<bool> {
    let (svc, id) = of(&state, outbox_id)?;
    svc.cancel_send(OutboxId(id)).map_err(err)
}

#[tauri::command]
pub fn address_suggestions(
    state: State<'_, AppState>,
    account: AccountNo,
    prefix: String,
) -> CmdResult<Vec<String>> {
    svc(&state, account)?
        .address_suggestions(&prefix, 8)
        .map_err(err)
}

/// The thread the window shows now: its new mail needs no notification.
#[tauri::command]
pub fn thread_open(state: State<'_, AppState>, thrid: Option<MailId>) {
    state.set_open_thread(thrid);
}

/// What the last click on a notification or on "Diagnostics" in the tray
/// opens; each click is handed out once.
/// A thread that no longer exists opens the Primary tab of its account.
#[tauri::command]
pub fn take_target(state: State<'_, AppState>) -> CmdResult<Option<dto::Target>> {
    if state.services().is_empty() {
        return Err("signed-out".into());
    }
    let there = |thrid| of(&state, thrid).is_ok_and(|(svc, id)| svc.get_thread(id).is_ok());
    Ok(state.take_target().map(|target| match target {
        Target::Thread(thrid) if there(thrid) => dto::Target::Thread {
            account: thrid.account,
            thrid,
        },
        Target::Thread(InAccount { account, .. }) | Target::Primary(account) => {
            dto::Target::Primary { account }
        }
        Target::Account(account) => dto::Target::Account { account },
        Target::Diagnostics => dto::Target::Diagnostics,
    }))
}

/// Everything on the Diagnostics screen. Off the main thread: it waits for
/// macOS to report the notification permission.
#[tauri::command(async)]
pub fn diagnostics(state: State<'_, AppState>, account: AccountNo) -> CmdResult<dto::Diagnostics> {
    let svc = svc(&state, account)?;
    let sync = state.sync(account);
    let history = sync.history();
    let problem = sync.problem();
    let mut health: dto::Health = svc.health().map_err(err)?.into();
    health.sync_busy = sync.busy();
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
pub fn sync_now(state: State<'_, AppState>, account: AccountNo) -> CmdResult<()> {
    match state.sync(account).wake() {
        true => Ok(()),
        false => Err("sync is not running".into()),
    }
}

/// Shows the newest log file in the file manager.
#[tauri::command]
pub fn show_log_file(app: AppHandle) -> CmdResult<()> {
    let file = logging::newest_file().ok_or("there is no log file")?;
    app.opener().reveal_item_in_dir(file).map_err(err)
}

/// Roligmail's page in System Settings > Notifications of macOS. Elsewhere the
/// window has no button for it.
const NOTIFICATION_SETTINGS: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=io.github.abtektas.roligmail";

#[tauri::command]
pub fn open_notification_settings(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url(NOTIFICATION_SETTINGS, None::<&str>)
        .map_err(err)
}
