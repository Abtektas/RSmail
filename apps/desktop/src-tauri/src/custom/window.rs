//! What the window may ask for. It names a command and a mail; what runs, the
//! mail's text and the user's consent never pass through it, so a page that
//! got out of hand cannot agree in the user's place.

use super::commands::{Command, Input};
use super::runner::{Address, Mail, Output, RunError};
use super::theme::{self, Theme};
use super::{Consent, Outcome, UserCommands, menu};
use crate::commands::{CmdResult, err, svc};
use crate::dto;
use crate::state::AppState;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use tauri_plugin_opener::OpenerExt;

#[derive(Serialize)]
pub struct Entry {
    id: String,
    title: String,
    key: Option<String>,
}

/// The commands, and a sentence on each mistake in the file.
#[tauri::command]
pub fn user_commands(app: AppHandle, user: State<'_, UserCommands>) -> (Vec<Entry>, Vec<String>) {
    let list = user.list();
    if let Err(e) = menu::show(&app, &list.commands) {
        tracing::warn!("command menu not filled: {e}");
    }
    let entry = |c: Command| Entry {
        id: c.id,
        title: c.title,
        key: c.key,
    };
    (
        list.commands.into_iter().map(entry).collect(),
        list.problems,
    )
}

/// Runs a command on a mail; asks first if this entry is new. `None`: the
/// user said no.
#[tauri::command]
pub async fn run_user_command(
    app: AppHandle,
    state: State<'_, AppState>,
    user: State<'_, UserCommands>,
    msgid: String,
    id: String,
) -> CmdResult<Option<Output>> {
    // The download and the question take time, and `cancel` ends only a
    // program that runs already.
    let before = user.cancels();
    let still_wanted = || match user.cancels() == before {
        true => Ok(()),
        false => Err(err(RunError::Cancelled)),
    };
    let (m, text) = svc(&state)?
        .message_text(dto::parse_id(&msgid)?)
        .await
        .map_err(err)?;
    let mail = Mail {
        from: Address {
            name: m.from.name,
            address: m.from.address.unwrap_or(m.from.raw),
        },
        to: m.to,
        cc: m.cc,
        date: m.date,
        subject: m.subject,
        text,
    };
    still_wanted()?;
    let consent = match user.run(&id, &mail).await.map_err(err)? {
        Outcome::Finished(output) => return Ok(Some(output)),
        Outcome::NeedsConsent(consent) => consent,
    };
    if !ask(app, &consent).await? {
        return Ok(None);
    }
    still_wanted()?;
    user.allow(&id, &consent.hash)?;
    match user.run(&id, &mail).await.map_err(err)? {
        Outcome::Finished(output) => Ok(Some(output)),
        Outcome::NeedsConsent(_) => Err("the command was changed in the meantime".into()),
    }
}

const RUN: &str = "Run";

/// A dialog of macOS on the window of Roligmail, so it is clear who asks.
/// Return and Escape mean no.
async fn ask(app: AppHandle, consent: &Consent) -> CmdResult<bool> {
    let c = &consent.command;
    let (title, text) = (format!("Run “{}”?", c.title), question(c)?);
    let answer = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app
            .dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Warning)
            // The first button is the one Return presses.
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Cancel".into(),
                RUN.into(),
            ));
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.parent(&window);
        }
        dialog.blocking_show_with_result()
    });
    let answer = answer.await.map_err(err)?;
    Ok(matches!(answer, MessageDialogResult::Custom(b) if b == RUN))
}

/// More than this does not fit on a small screen, and what the user cannot
/// see they cannot agree to.
const MAX_QUESTION: usize = 1200;
const MAX_ARGS: usize = 12;

fn question(c: &Command) -> CmdResult<String> {
    let mut text = format!(
        "This program can do anything you can do, and can pass the mail on. Run it only if you know what it does.\n\nProgram:\n{}\n",
        c.program
    );
    if !c.args.is_empty() {
        text.push_str("\nArguments:\n");
    }
    for (i, arg) in c.args.iter().enumerate() {
        text.push_str(&format!("{}. {arg}\n", i + 1));
    }
    text.push_str(match c.input {
        Input::Json => "\nIt gets the whole mail.",
        Input::Text => "\nIt gets the text of the mail.",
    });
    if c.args.len() > MAX_ARGS || text.chars().count() > MAX_QUESTION {
        return Err("the command is too long to show before it runs; put it into a script of yours and name that as the program".into());
    }
    Ok(text)
}

#[tauri::command]
pub fn cancel_user_command(user: State<'_, UserCommands>) {
    user.cancel();
}

/// The user's colours and sizes, or a sentence on each mistake.
#[tauri::command]
pub fn user_theme(user: State<'_, UserCommands>) -> Result<Theme, Vec<String>> {
    theme::load(user.dir())
}

/// Shows the folder of `commands.toml` and `theme.toml` in the Finder.
#[tauri::command]
pub fn show_custom_folder(app: AppHandle, user: State<'_, UserCommands>) -> CmdResult<()> {
    app.opener()
        .open_path(user.dir().to_string_lossy(), None::<&str>)
        .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(args: &[&str]) -> Command {
        Command {
            id: "a".into(),
            title: "A".into(),
            key: None,
            program: "/bin/echo".into(),
            args: args.iter().map(|a| (*a).into()).collect(),
            input: Input::Text,
        }
    }

    #[test]
    fn the_question_shows_every_argument_on_its_own_line() {
        let text = question(&command(&["a b", "c"])).unwrap();
        assert!(text.contains("\nProgram:\n/bin/echo\n"));
        assert!(text.contains("\n1. a b\n2. c\n"));
    }

    #[test]
    fn what_does_not_fit_is_refused_and_not_cut() {
        assert!(question(&command(&["x".repeat(2000).as_str()])).is_err());
        assert!(question(&command(&["x"; 13])).is_err());
    }
}
