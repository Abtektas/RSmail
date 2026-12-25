//! The summary over an open mail, made on this Mac (`roligmail_core::summary`).
//! No summary is a normal answer: the window then shows nothing.

use crate::commands::{CmdResult, err, svc};
use crate::dto;
use crate::settings::{Settings, SettingsFile};
use crate::state::{AppState, Service};
use crate::translation;
use crate::work::Work;
use roligmail_core::mime::ParsedMessage;
use roligmail_core::summary::{self, Cancel, Model, Outcome};
use roligmail_core::translate;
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
    #[serde(rename_all = "camelCase")]
    Possible {
        /// Only when the user asks for it.
        on_request: bool,
        /// About as many characters as it will have.
        room: usize,
    },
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
    summaries: State<'_, Summaries>,
    msgid: String,
    text: Option<String>,
) -> CmdResult<Summary> {
    let (svc, id) = (svc(&state)?, dto::parse_id(&msgid)?);
    let settings = settings.get();
    if !settings.summaries {
        return Ok(Summary::None);
    }
    let options = settings.summary.options;
    if let Some(kept) = svc.kept_summary(id, options).map_err(err)? {
        let text = move |cancel: &Cancel| Ok(in_my_language(kept, &settings, cancel));
        let text = summaries.0.run(id, text).await?;
        return Ok(Summary::Done { text });
    }
    spawn_blocking(move || {
        let Some(text) = text else {
            return Ok(Summary::None);
        };
        let possible = summary::model() == Model::Ready
            && svc
                .summary_request(id, &text, options)
                .map_err(err)?
                .is_some();
        Ok(if possible {
            Summary::Possible {
                on_request: settings.summary.on_request,
                room: options.usual_chars(),
            }
        } else {
            Summary::None
        })
    })
    .await
    .map_err(err)?
}

/// The characters to keep free over a mail that opens: with a summary that is
/// kept or will probably be made without a click. Each error means none.
pub fn room(svc: &Service, id: u64, parsed: &ParsedMessage, settings: &Settings) -> Option<usize> {
    let options = settings.summary.options;
    let kept = || matches!(svc.kept_summary(id, options), Ok(Some(_)));
    let made = || {
        !settings.summary.on_request
            && summary::model() == Model::Ready
            && svc.expects_summary(id, parsed, options).unwrap_or(false)
    };
    (settings.summaries && (kept() || made())).then(|| options.usual_chars())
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
    let settings = settings.get();
    if !settings.summaries {
        return Ok(None);
    }
    let make = move |cancel: &Cancel| {
        let options = settings.summary.options;
        let made = svc
            .summarize_message(id, &text, options, &mut summary::with_macos(cancel))
            .map_err(|e| {
                tracing::info!(class = e.class(), "no summary");
                err(e)
            })?;
        Ok(made.map(|text| in_my_language(text, &settings, cancel)))
    };
    summaries.0.run(id, make).await
}

/// The mail was closed.
#[tauri::command]
pub fn stop_summary(summaries: State<'_, Summaries>, msgid: String) -> CmdResult<()> {
    summaries.0.stop(dto::parse_id(&msgid)?);
    Ok(())
}

/// `text` in the user's language, if they chose so and macOS can do it now;
/// else as it is. The model itself is not asked for another language: it
/// often stays in that of the mail or adds things (docs/f6-local-llm.md).
fn in_my_language(text: String, settings: &Settings, cancel: &Cancel) -> String {
    let target = translation::target(&settings.translation);
    if !settings.summary.translate {
        return text;
    }
    let Some(source) = translate::language_of(&text).filter(|s| *s != target) else {
        return text;
    };
    let done = translate::with_macos(&source, &target, cancel)(std::slice::from_ref(&text));
    match done {
        Ok(Outcome::Done(mut texts)) if texts.len() == 1 => texts.remove(0),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window reads these names.
    #[test]
    fn answers_have_a_kind() {
        let json = |s| serde_json::to_value(s).unwrap();
        assert_eq!(json(Summary::None), serde_json::json!({"kind": "none"}));
        let possible = Summary::Possible {
            on_request: true,
            room: 190,
        };
        assert_eq!(
            json(possible),
            serde_json::json!({"kind": "possible", "onRequest": true, "room": 190})
        );
        let done = Summary::Done { text: "a".into() };
        assert_eq!(json(done), serde_json::json!({"kind": "done", "text": "a"}));
    }
}
