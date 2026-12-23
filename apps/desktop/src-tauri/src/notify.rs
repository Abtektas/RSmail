//! Which notifications to show, and what a click on one opens.
//!
//! One thread handles the events in order, so a notification is not posted
//! after the check that would withdraw it.

use crate::events::Outgoing;
use crate::platform::notifications::{self, Note};
use crate::settings::SettingsFile;
use crate::state::{AppState, Service};
use crate::tray;
use roligmail_core::compose::prefill::mailbox_key;
use roligmail_core::events::SyncProblem;
use roligmail_core::store::{Category, InboxMessage, Sender, View};
use std::sync::mpsc;
use tauri::{AppHandle, Emitter, Manager};

/// More threads than this at once become one notification.
const MOST_AT_ONCE: usize = 3;
const APP: &str = "Roligmail";
const SUMMARY: &str = "new-mail";
const SIGNED_OUT: &str = "signed-out";

const PRIMARY: View = View::Inbox(Category::Primary);

/// What the window shows after a click outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Thread(u64),
    Primary,
    /// Asked for in the tray menu, not by a notification.
    Diagnostics,
}

/// The id of a mail notification is its `gm_thrid`; the others have a name.
fn target_of(id: &str) -> Option<Target> {
    match id {
        SUMMARY => Some(Target::Primary),
        _ => id.parse().ok().map(Target::Thread),
    }
}

fn sender_text(from: &Sender) -> String {
    let filled = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    filled(&from.name)
        .or_else(|| filled(&from.address))
        .unwrap_or_else(|| from.raw.clone())
}

/// The notifications for `new` mail, oldest first. `open` is the thread the
/// user is looking at; `show` allows sender and subject.
fn mail_notes(new: &[InboxMessage], me: &str, open: Option<u64>, show: bool) -> Vec<Note> {
    let own = |m: &InboxMessage| {
        let from = m.from.address.as_deref();
        from.is_some_and(|a| mailbox_key(a) == mailbox_key(me))
    };
    let wanted: Vec<_> = new
        .iter()
        .filter(|m| m.unread && m.category == Category::Primary)
        .filter(|m| !own(m) && open != Some(m.thrid))
        .collect();
    // One for each thread, about its newest message.
    let mut notes: Vec<Note> = Vec::new();
    for m in &wanted {
        let id = m.thrid.to_string();
        notes.retain(|n| n.id != id);
        let (title, body) = match show {
            true if m.subject.trim().is_empty() => (sender_text(&m.from), "(no subject)".into()),
            true => (sender_text(&m.from), m.subject.clone()),
            false => (APP.into(), "New mail".into()),
        };
        notes.push(Note { id, title, body });
    }
    if notes.len() > MOST_AT_ONCE {
        return vec![Note {
            id: SUMMARY.into(),
            title: APP.into(),
            body: format!("{} new messages", wanted.len()),
        }];
    }
    notes
}

fn send_failed_note(draft_id: i64) -> Note {
    Note {
        id: format!("send-failed-{draft_id}"),
        title: "Message not sent".into(),
        body: "Gmail refused it. The message is back in Drafts.".into(),
    }
}

fn signed_out_note() -> Note {
    Note {
        id: SIGNED_OUT.into(),
        title: "Sign-in expired".into(),
        body: "Sign in again to get new mail.".into(),
    }
}

enum Event {
    NewMail(Vec<u64>),
    /// Empty: any thread may have changed.
    ThreadsChanged(Vec<u64>),
    SendFailed(i64),
    SignedOut(bool),
}

/// Hands events to the notification thread. Managed only when the app runs
/// from a bundle.
struct Notifier(mpsc::Sender<Event>);

/// Call once, before the app runs: a click may be what launched it.
pub fn setup(app: &AppHandle) {
    if !notifications::available() {
        tracing::info!("notifications are off: not running from an app bundle");
        return;
    }
    let clicked = app.clone();
    notifications::on_click(move |id| {
        if let Some(target) = target_of(&id) {
            clicked.state::<AppState>().set_target(target);
        }
        tray::show_window(&clicked);
        let _ = clicked.emit("open-target", ());
    });
    let (tx, rx) = mpsc::channel();
    app.manage(Notifier(tx));
    let app = app.clone();
    std::thread::spawn(move || {
        // Unknown at first: a notification of the last run may still show.
        let mut signed_out = None;
        for event in rx {
            if let Event::SignedOut(now) = event
                && signed_out.replace(now) == Some(now)
            {
                continue;
            }
            handle(&app, event);
        }
    });
}

/// Asks for permission, if notifications are on.
pub fn ask(app: &AppHandle) {
    if app.try_state::<Notifier>().is_some() && app.state::<SettingsFile>().get().notifications {
        notifications::ask();
    }
}

/// Takes an event on its way to the window.
pub fn follow(app: &AppHandle, event: &Outgoing) {
    let Some(notifier) = app.try_state::<Notifier>() else {
        return;
    };
    let event = match event {
        Outgoing::NewMail(ids) => Event::NewMail(ids.clone()),
        Outgoing::ThreadsChanged(ids) => Event::ThreadsChanged(ids.clone()),
        Outgoing::SendFailed { draft_id, .. } => Event::SendFailed(*draft_id),
        Outgoing::SyncStatus(h) => Event::SignedOut(h.problem == Some(SyncProblem::SignedOut)),
        _ => return,
    };
    let _ = notifier.0.send(event);
}

fn handle(app: &AppHandle, event: Event) {
    let settings = app.state::<SettingsFile>().get();
    let service = app.state::<AppState>().service();
    let notes = match event {
        Event::ThreadsChanged(ids) => {
            if let Some(svc) = service {
                withdraw_read(&svc, &ids);
            }
            return;
        }
        Event::SignedOut(false) => return notifications::withdraw(&[SIGNED_OUT.into()]),
        _ if !settings.notifications => return,
        Event::SignedOut(true) => vec![signed_out_note()],
        Event::SendFailed(draft_id) => vec![send_failed_note(draft_id)],
        Event::NewMail(ids) => {
            let Some(svc) = service else { return };
            let new = match svc.inbox_messages(&ids) {
                Ok(new) => new,
                Err(e) => {
                    return tracing::warn!(class = e.class(), "no notification: database not read");
                }
            };
            let show = settings.show_sender_and_subject;
            mail_notes(&new, svc.email(), thread_in_sight(app), show)
        }
    };
    notes
        .iter()
        .for_each(|n| notifications::post(n, settings.notification_sound));
}

/// The open thread, if the window has the focus.
fn thread_in_sight(app: &AppHandle) -> Option<u64> {
    let window = app.get_webview_window("main")?;
    let focused = window.is_focused().unwrap_or(false);
    app.state::<AppState>().open_thread().filter(|_| focused)
}

/// Withdraws the notifications of the `changed` threads (empty: of all) that
/// have no unread mail in Primary any more.
fn withdraw_read(svc: &Service, changed: &[u64]) {
    let delivered = notifications::delivered();
    let threads: Vec<u64> = delivered
        .iter()
        .filter_map(|id| match target_of(id) {
            Some(Target::Thread(t)) => Some(t),
            _ => None,
        })
        .filter(|t| changed.is_empty() || changed.contains(t))
        .collect();
    // On an error the notifications stay: better one too many.
    let Ok(unread) = svc.unread_of(PRIMARY, &threads) else {
        return;
    };
    let mut gone: Vec<String> = threads
        .iter()
        .filter(|t| !unread.contains(t))
        .map(u64::to_string)
        .collect();
    if delivered.iter().any(|id| id == SUMMARY) && svc.unread_threads(PRIMARY).is_ok_and(|n| n == 0)
    {
        gone.push(SUMMARY.into());
    }
    if !gone.is_empty() {
        notifications::withdraw(&gone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "me@example.com";

    fn mail(thrid: u64) -> InboxMessage {
        InboxMessage {
            thrid,
            from: Sender {
                name: Some("Alice".into()),
                address: Some("alice@example.com".into()),
                raw: "Alice <alice@example.com>".into(),
            },
            subject: format!("Subject {thrid}"),
            unread: true,
            category: Category::Primary,
        }
    }

    fn note(id: &str, title: &str, body: &str) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            body: body.into(),
        }
    }

    #[test]
    fn shows_sender_and_subject() {
        assert_eq!(
            mail_notes(&[mail(7)], ME, None, true),
            [note("7", "Alice", "Subject 7")]
        );
    }

    #[test]
    fn names_neither_when_the_setting_is_off() {
        let mut m = mail(7);
        m.subject = String::new();
        assert_eq!(
            mail_notes(&[m], ME, None, false),
            [note("7", "Roligmail", "New mail")]
        );
    }

    #[test]
    fn falls_back_to_the_address_and_to_no_subject() {
        let mut m = mail(7);
        m.from.name = None;
        m.subject = " ".into();
        assert_eq!(
            mail_notes(std::slice::from_ref(&m), ME, None, true),
            [note("7", "alice@example.com", "(no subject)")]
        );
        m.from.address = None;
        let notes = mail_notes(&[m], ME, None, true);
        assert_eq!(notes[0].title, "Alice <alice@example.com>");
    }

    #[test]
    fn skips_read_own_and_promotional_mail() {
        let (mut read, mut own, mut promotion) = (mail(1), mail(2), mail(3));
        read.unread = false;
        own.from.address = Some("Me@Example.com".into());
        promotion.category = Category::Promotions;
        assert!(mail_notes(&[read, own, promotion], ME, None, true).is_empty());
    }

    #[test]
    fn skips_only_the_thread_in_sight() {
        let notes = mail_notes(&[mail(1), mail(2)], ME, Some(1), true);
        assert_eq!(notes, [note("2", "Alice", "Subject 2")]);
    }

    #[test]
    fn one_thread_gives_one_notification_about_its_newest_mail() {
        let mut newer = mail(1);
        newer.subject = "Newer".into();
        assert_eq!(
            mail_notes(&[mail(1), newer], ME, None, true),
            [note("1", "Alice", "Newer")]
        );
    }

    #[test]
    fn more_than_three_threads_become_a_summary() {
        let three: Vec<_> = (1..=3).map(mail).collect();
        assert_eq!(mail_notes(&three, ME, None, true).len(), 3);
        // Five messages in four threads.
        let more: Vec<_> = [1, 2, 3, 4, 4].map(mail).into();
        assert_eq!(
            mail_notes(&more, ME, None, true),
            [note("new-mail", "Roligmail", "5 new messages")]
        );
    }

    #[test]
    fn ids_lead_back_to_their_target() {
        let notes = mail_notes(&[mail(u64::MAX)], ME, None, true);
        assert_eq!(target_of(&notes[0].id), Some(Target::Thread(u64::MAX)));
        assert_eq!(target_of(SUMMARY), Some(Target::Primary));
        assert_eq!(target_of(&signed_out_note().id), None);
        assert_eq!(target_of(&send_failed_note(4).id), None);
    }

    /// `cargo test` does not run from a bundle.
    #[test]
    fn off_outside_a_bundle() {
        assert!(!notifications::available());
    }
}
