//! Translating the open mail, on this Mac (`roligmail_core::translate`). The
//! window names a mail; the language, the text and the user's choice for that
//! language are looked up here.

use crate::commands::{CmdResult, err, svc};
use crate::dto;
use crate::settings::{Choice, SettingsFile, Translation};
use crate::state::{AppState, Service};
use crate::work::Work;
use objc2_foundation::NSLocale;
use roligmail_core::service::Show;
use roligmail_core::translate::{self, Availability, Cancel, Outcome, Stopped};
use serde::Serialize;
use std::sync::Arc;
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

/// The translations under way.
#[derive(Default)]
pub struct Translations(Work);

/// What the bar over a mail offers.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub source: String,
    pub target: String,
    /// `false`: macOS has to download a language first.
    pub installed: bool,
    /// Translate without asking.
    pub always: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Answer {
    /// `mail://…/msg/<id>.html?lang=<target>` has the mail now.
    Done {
        subject: String,
        target: String,
    },
    NotInstalled,
    Unsupported,
    Cancelled,
}

/// `nb` of `nb-NO`. Norwegian without a variety is Bokmål.
fn primary(code: &str) -> &str {
    match code.split('-').next().unwrap_or(code) {
        "no" => "nb",
        code => code,
    }
}

/// The first language in the settings of macOS.
pub fn system_language() -> String {
    let first = NSLocale::preferredLanguages().firstObject();
    let first = first.map_or("en".to_owned(), |l| l.to_string());
    primary(&first).to_owned()
}

pub fn target(settings: &Translation) -> String {
    settings.target.clone().unwrap_or_else(system_language)
}

/// Whether to offer a translation, and if so whether to do it unasked.
fn wanted(settings: &Translation, source: &str, target: &str) -> Option<bool> {
    if primary(source) == primary(target) {
        return None;
    }
    let choice = settings.languages.get(primary(source)).copied();
    match choice.or(settings.others) {
        Some(Choice::Never) => None,
        choice => Some(choice == Some(Choice::Always)),
    }
}

/// `None`: the mail is in the user's language, in one that is not clear or
/// not wanted, or in one macOS cannot translate.
#[tauri::command]
pub async fn translation_offer(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    msgid: String,
) -> CmdResult<Option<Offer>> {
    let (svc, id) = (svc(&state)?, dto::parse_id(&msgid)?);
    let settings = settings.get().translation;
    spawn_blocking(move || offer(&svc, id, &settings))
        .await
        .map_err(err)?
}

fn offer(svc: &Arc<Service>, id: u64, settings: &Translation) -> CmdResult<Option<Offer>> {
    let Some(source) = svc.message_language(id).map_err(err)? else {
        return Ok(None);
    };
    let target = target(settings);
    let Some(always) = wanted(settings, &source, &target) else {
        return Ok(None);
    };
    let installed = match translate::availability(&source, &target).map_err(err)? {
        Availability::Installed => true,
        Availability::NotInstalled => false,
        Availability::Unsupported => return Ok(None),
    };
    Ok(Some(Offer {
        source: primary(&source).to_owned(),
        target,
        installed,
        always,
    }))
}

/// Translates a mail and keeps the result, so the frame can load it.
#[tauri::command]
pub async fn translate(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    translations: State<'_, Translations>,
    msgid: String,
    show: dto::Show,
) -> CmdResult<Answer> {
    let (svc, id) = (svc(&state)?, dto::parse_id(&msgid)?);
    let target = target(&settings.get().translation);
    translations
        .0
        .run(id, move |cancel| {
            run(&svc, id, show.into(), &target, cancel)
        })
        .await
}

fn run(
    svc: &Arc<Service>,
    id: u64,
    show: Show,
    target: &str,
    cancel: &Cancel,
) -> CmdResult<Answer> {
    let Some(source) = svc.message_language(id).map_err(err)? else {
        return Ok(Answer::Unsupported);
    };
    let mut macos = translate::with_macos(&source, target, cancel);
    let done = svc
        .translate_message(id, show, (&source, target), &mut macos)
        .map_err(err)?;
    Ok(match done {
        Some(Outcome::Done(t)) => Answer::Done {
            subject: t.subject,
            target: target.to_owned(),
        },
        Some(Outcome::Stopped(Stopped::NotInstalled)) => Answer::NotInstalled,
        Some(Outcome::Stopped(Stopped::Unsupported)) => Answer::Unsupported,
        // The mail is gone, or the window no longer shows it.
        Some(Outcome::Stopped(Stopped::Cancelled)) | None => Answer::Cancelled,
    })
}

/// The mail was closed.
#[tauri::command]
pub fn stop_translation(translations: State<'_, Translations>, msgid: String) -> CmdResult<()> {
    translations.0.stop(dto::parse_id(&msgid)?);
    Ok(())
}

#[tauri::command]
pub fn translation_settings(settings: State<'_, SettingsFile>) -> Translation {
    settings.get().translation
}

/// Which of `languages` this Mac can translate now, into the user's own.
#[tauri::command]
pub async fn installed_languages(
    settings: State<'_, SettingsFile>,
    languages: Vec<String>,
) -> CmdResult<Vec<String>> {
    let target = target(&settings.get().translation);
    let installed = move |code: &String| {
        translate::availability(code, &target).is_ok_and(|a| a == Availability::Installed)
    };
    spawn_blocking(move || languages.into_iter().filter(installed).collect())
        .await
        .map_err(err)
}

/// General > Language & Region, where "Translation Languages…" downloads
/// them.
const LANGUAGE_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.Localization-Settings.extension";

#[tauri::command]
pub fn open_language_settings(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url(LANGUAGE_SETTINGS, None::<&str>)
        .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_for_a_language_decides() {
        let settings = Translation {
            target: Some("tr".into()),
            languages: [
                ("nb".to_owned(), Choice::Always),
                ("en".to_owned(), Choice::Never),
            ]
            .into(),
            others: None,
        };
        assert_eq!(target(&settings), "tr");
        assert_eq!(wanted(&settings, "nb", "tr"), Some(true));
        assert_eq!(wanted(&settings, "de", "tr"), Some(false));
        assert_eq!(wanted(&settings, "en", "tr"), None);
        assert_eq!(wanted(&settings, "tr", "tr"), None);
        assert_eq!(wanted(&settings, "pt-BR", "pt"), None);

        let quiet = Translation {
            others: Some(Choice::Never),
            ..settings
        };
        assert_eq!(wanted(&quiet, "nb", "tr"), Some(true));
        assert_eq!(wanted(&quiet, "de", "tr"), None);
    }

    #[test]
    fn the_language_of_macos_has_no_region() {
        assert_eq!(
            (primary("nb-NO"), primary("no"), primary("tr")),
            ("nb", "nb", "tr")
        );
        assert!(!system_language().contains('-'));
    }

    /// The window reads these names.
    #[test]
    fn answers_have_a_kind() {
        assert_eq!(
            serde_json::to_value(Answer::NotInstalled).unwrap(),
            serde_json::json!({"kind": "notInstalled"})
        );
    }
}
