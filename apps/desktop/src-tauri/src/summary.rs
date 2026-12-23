//! The summary over an open mail, made on this Mac (`roligmail_core::summary`).
//! No summary is a normal answer: the window then shows nothing.

use crate::commands::{CmdResult, err, svc};
use crate::dto;
use crate::settings::SettingsFile;
use crate::state::AppState;
use crate::work::Work;
use roligmail_core::summary::{self, Availability};
use serde::Serialize;
use tauri::State;
use tauri::async_runtime::spawn_blocking;

/// The summaries under way.
#[derive(Default)]
pub struct Summaries(Work);

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Summary {
    None,
    /// [`summarize`] can make one.
    Possible,
    Done {
        text: String,
    },
}

/// What there is for a mail now, without asking the model. `text` is what the
/// window shows of it, once its frame has sent that.
#[tauri::command]
pub async fn summary(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    msgid: String,
    text: Option<String>,
) -> CmdResult<Summary> {
    let (svc, id) = (svc(&state)?, dto::parse_id(&msgid)?);
    if !settings.get().summaries {
        return Ok(Summary::None);
    }
    spawn_blocking(move || {
        if let Some(text) = svc.kept_summary(id).map_err(err)? {
            return Ok(Summary::Done { text });
        }
        let Some(text) = text else {
            return Ok(Summary::None);
        };
        let possible = summary::availability() == Availability::Installed
            && svc.summary_request(id, &text).map_err(err)?.is_some();
        Ok(if possible {
            Summary::Possible
        } else {
            Summary::None
        })
    })
    .await
    .map_err(err)?
}

/// Makes the summary of a mail and keeps it.
#[tauri::command]
pub async fn summarize(
    state: State<'_, AppState>,
    settings: State<'_, SettingsFile>,
    summaries: State<'_, Summaries>,
    msgid: String,
    text: String,
) -> CmdResult<Option<String>> {
    let (svc, id) = (svc(&state)?, dto::parse_id(&msgid)?);
    if !settings.get().summaries {
        return Ok(None);
    }
    let make = move |cancel: &summary::Cancel| {
        svc.summarize_message(id, &text, &mut summary::with_macos(cancel))
            .map_err(|e| {
                tracing::info!(class = e.class(), "no summary");
                err(e)
            })
    };
    summaries.0.run(id, make).await
}

/// The mail was closed.
#[tauri::command]
pub fn stop_summary(summaries: State<'_, Summaries>, msgid: String) -> CmdResult<()> {
    summaries.0.stop(dto::parse_id(&msgid)?);
    Ok(())
}

/// Whether summaries are on, and whether this Mac can make them now.
#[tauri::command]
pub fn summary_settings(settings: State<'_, SettingsFile>) -> (bool, bool) {
    let ready = summary::availability() == Availability::Installed;
    (settings.get().summaries, ready)
}

#[tauri::command]
pub fn set_summaries(settings: State<'_, SettingsFile>, on: bool) -> CmdResult<()> {
    settings.update(|s| s.summaries = on).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window reads these names.
    #[test]
    fn answers_have_a_kind() {
        let json = |s| serde_json::to_value(s).unwrap();
        assert_eq!(json(Summary::None), serde_json::json!({"kind": "none"}));
        let done = Summary::Done { text: "a".into() };
        assert_eq!(json(done), serde_json::json!({"kind": "done", "text": "a"}));
    }
}
