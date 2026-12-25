//! S/MIME for the window: the smart card, and whom mail can be encrypted to.
//! The window never names a file: the user picks them in a system dialog.

use crate::commands::{CmdResult, err, of, svc};
use crate::dto::MailId;
use crate::settings::{Settings, SettingsFile};
use crate::state::AppState;
use roligmail_core::CoreError;
use roligmail_core::accounts::AccountNo;
use roligmail_core::service::CardKey;
use roligmail_core::smime::SmimeError;
use roligmail_core::smime::card::{Unlock, usual_module};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

/// A certificate is a few KB.
const MAX_CERTIFICATE: u64 = 1024 * 1024;

/// What the user did to unlock the card.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Key {
    pin: Option<String>,
    /// They will type it at the reader.
    pad: bool,
}

impl From<Key> for Unlock {
    fn from(k: Key) -> Self {
        match k.pin {
            Some(pin) => Unlock::pin(pin),
            None if k.pad => Unlock::Pad,
            None => Unlock::No,
        }
    }
}

/// `smime:` and a code of [`SmimeError::code`] for what the window explains.
pub fn failure(e: CoreError) -> String {
    match e {
        CoreError::Smime(SmimeError::NoCertificate(who)) => {
            format!("smime:no-certificate:{}", who.join(", "))
        }
        CoreError::Smime(e) => format!("smime:{}", e.code()),
        e => err(e),
    }
}

/// The PKCS#11 library: the one the user chose, else that of OpenSC. Only on
/// Linux: macOS does not let the signed app load the library of someone else.
pub fn module(settings: &Settings) -> Result<PathBuf, SmimeError> {
    if !cfg!(target_os = "linux") {
        return Err(SmimeError::NoModule);
    }
    let chosen = settings.card_library.as_ref().map(PathBuf::from);
    chosen.or_else(usual_module).ok_or(SmimeError::NoModule)
}

/// Runs `f` off the main thread, with the card.
pub async fn with_card<T: Send + 'static>(
    state: &AppState,
    settings: &SettingsFile,
    key: Key,
    f: impl FnOnce(&CardKey<'_>) -> roligmail_core::Result<T> + Send + 'static,
) -> CmdResult<T> {
    let module = module(&settings.get()).map_err(|e| failure(e.into()))?;
    let card = state.card();
    spawn_blocking(move || {
        f(&CardKey {
            card: &card,
            module: &module,
            unlock: key.into(),
        })
    })
    .await
    .map_err(err)?
    .map_err(failure)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnCertificate {
    name: String,
    emails: Vec<String>,
    issuer: String,
    until: i64,
    signs: bool,
    encrypts: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    /// `None`: no library was found.
    path: Option<PathBuf>,
    /// By the user.
    chosen: bool,
}

/// Which library reads the card. Does not touch the card.
#[tauri::command]
pub fn card_library(settings: State<'_, SettingsFile>) -> Library {
    let s = settings.get();
    Library {
        path: module(&s).ok(),
        chosen: s.card_library.is_some(),
    }
}

/// The user picks the library, which then runs inside the app. `false` when
/// they cancel.
#[tauri::command]
pub async fn choose_card_library(
    app: AppHandle,
    settings: State<'_, SettingsFile>,
) -> CmdResult<bool> {
    let dialog = app.dialog().file().add_filter("PKCS#11", &["so"]);
    let Some(file) = dialog.blocking_pick_file() else {
        return Ok(false);
    };
    let path = file.into_path().map_err(err)?;
    let path = path.to_str().ok_or("not a readable path")?.to_owned();
    settings
        .update(|s| s.card_library = Some(path))
        .map_err(err)?;
    Ok(true)
}

/// Back to the library of OpenSC.
#[tauri::command]
pub fn reset_card_library(settings: State<'_, SettingsFile>) -> CmdResult<()> {
    settings.update(|s| s.card_library = None).map_err(err)
}

/// The certificates of the user on the card. Needs no PIN.
#[tauri::command]
pub async fn card_certificates(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
) -> CmdResult<Vec<OwnCertificate>> {
    let all = with_card(&state, &settings, Key::default(), |k| {
        Ok(k.card.certs(k.module)?)
    })
    .await?;
    Ok(all
        .into_iter()
        .filter(|c| !c.ca)
        .map(|c| OwnCertificate {
            name: c.name,
            emails: c.emails,
            issuer: c.issuer_name,
            until: c.not_after,
            signs: c.signs,
            encrypts: c.encrypts,
        })
        .collect())
}

/// Decrypts a mail that is downloaded. Fails with `smime:pin` when the card
/// wants its PIN first.
#[tauri::command]
pub async fn open_encrypted(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    msgid: MailId,
    key: Key,
) -> CmdResult<()> {
    let (svc, id) = of(&state, msgid)?;
    with_card(&state, &settings, key, move |k| svc.open_encrypted(id, k)).await
}

/// The user says that whoever signed this mail is its sender.
#[tauri::command(async)]
pub fn trust_signer(state: State<'_, AppState>, msgid: MailId) -> CmdResult<()> {
    let (svc, id) = of(&state, msgid)?;
    svc.trust_signer(id).map_err(failure)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Correspondent {
    email: String,
    name: String,
    issuer: String,
    until: i64,
}

/// Everyone that mail of this account can be encrypted to.
#[tauri::command]
pub fn correspondents(
    state: State<'_, AppState>,
    account: AccountNo,
) -> CmdResult<Vec<Correspondent>> {
    let all = svc(&state, account)?.correspondents().map_err(failure)?;
    Ok(all
        .into_iter()
        .map(|c| Correspondent {
            email: c.email,
            name: c.name,
            issuer: c.issuer,
            until: c.until,
        })
        .collect())
}

#[tauri::command]
pub fn forget_correspondent(
    state: State<'_, AppState>,
    account: AccountNo,
    email: String,
) -> CmdResult<()> {
    svc(&state, account)?
        .forget_correspondent(&email)
        .map_err(failure)
}

/// The user picks the certificate of someone else. Returns the addresses it
/// is for; none when they cancel.
#[tauri::command]
pub async fn add_certificate(
    app: AppHandle,
    state: State<'_, AppState>,
    account: AccountNo,
) -> CmdResult<Vec<String>> {
    let svc = svc(&state, account)?;
    let dialog = app.dialog().file();
    let dialog = dialog.add_filter("Certificates", &["cer", "crt", "pem", "der"]);
    let Some(file) = dialog.blocking_pick_file() else {
        return Ok(Vec::new());
    };
    let path = file.into_path().map_err(err)?;
    if std::fs::metadata(&path).map_err(err)?.len() > MAX_CERTIFICATE {
        return Err(failure(SmimeError::BadCertificate.into()));
    }
    let bytes = std::fs::read(&path).map_err(err)?;
    svc.add_certificate(&bytes).map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_gets_codes_and_the_addresses_without_a_certificate() {
        let who = vec!["a@example.com".into(), "b@example.com".into()];
        assert_eq!(
            failure(SmimeError::NoCertificate(who).into()),
            "smime:no-certificate:a@example.com, b@example.com"
        );
        let last = SmimeError::WrongPin { last: true };
        assert_eq!(failure(last.into()), "smime:last-pin");
        assert_eq!(failure(CoreError::NotFound), "not found");
    }

    #[test]
    fn a_key_says_how_the_card_is_unlocked() {
        let unlock = |json| Unlock::from(serde_json::from_str::<Key>(json).unwrap());
        assert!(matches!(unlock("{}"), Unlock::No));
        assert!(matches!(unlock(r#"{"pad": true}"#), Unlock::Pad));
        assert!(matches!(unlock(r#"{"pin": "1"}"#), Unlock::Pin(_)));
    }
}
