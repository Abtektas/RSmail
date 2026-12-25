//! Which notifications to show, and what a click on one opens.
//!
//! One thread handles the events in order, so a notification is not posted
//! after the check that would withdraw it.

use crate::dto::MailId;
use crate::events::Outgoing;
use crate::platform::notifications::{self, Note};
use crate::settings::SettingsFile;
use crate::state::{AppState, Service};
use crate::tray;
use roligmail_core::accounts::{self, AccountNo, InAccount};
use roligmail_core::compose::prefill::mailbox_key;
use roligmail_core::events::SyncProblem;
use roligmail_core::store::{Category, InboxMessage, Sender, View};
use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::mpsc;
use tauri::{AppHandle, Emitter, Manager};

/// More threads than this at once become one notification.
const MOST_AT_ONCE: usize = 3;
const APP: &str = "Roligmail";
const SUMMARY: &str = "new-mail";
const SIGNED_OUT: &str = "signed-out";
/// The id of the draft follows.
const SEND_FAILED: &str = "send-failed-";

const PRIMARY: View = View::Inbox(Category::Primary);

/// What the window shows after a click outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Thread(MailId),
    /// The Primary tab of an account.
    Primary(AccountNo),
    /// An account, for a notification that is not about its new mail.
    Account(AccountNo),
    /// Asked for in the tray menu, not by a notification.
    Diagnostics,
}

/// The id of a notification: its `gm_thrid` for mail, else a name, with the
/// number of its account in front.
fn note_id(account: AccountNo, name: impl Display) -> String {
    InAccount::new(account, name).to_string()
}

/// Takes [`note_id`] apart. Without a number it is from a version that had
/// one account only.
fn parts_of(id: &str) -> (AccountNo, &str) {
    let numbered = || {
        let (number, name) = id.split_once('-')?;
        Some((AccountNo::new(number.parse().ok()?)?, name))
    };
    numbered().unwrap_or((AccountNo::FIRST, id))
}

fn target_of(id: &str) -> Option<Target> {
    let (account, name) = parts_of(id);
    match name {
        SUMMARY => Some(Target::Primary(account)),
        SIGNED_OUT => Some(Target::Account(account)),
        _ if name.starts_with(SEND_FAILED) => Some(Target::Account(account)),
        _ => {
            let thrid = name.parse().ok()?;
            Some(Target::Thread(InAccount::new(account, thrid)))
        }
    }
}

fn sender_text(from: &Sender) -> String {
    let filled = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    filled(&from.name)
        .or_else(|| filled(&from.address))
        .unwrap_or_else(|| from.raw.clone())
}

/// The notifications for `new` mail of an account, oldest first; `me` is its
/// address. `open` is the thread the user is looking at; `show` allows sender
/// and subject.
fn mail_notes(
    new: &[InboxMessage],
    (account, me): (AccountNo, &str),
    open: Option<MailId>,
    show: bool,
) -> Vec<Note> {
    let own = |m: &InboxMessage| {
        let from = m.from.address.as_deref();
        from.is_some_and(|a| mailbox_key(a) == mailbox_key(me))
    };
    let wanted: Vec<_> = new
        .iter()
        .filter(|m| m.unread && m.category == Category::Primary)
        .filter(|m| !own(m) && open != Some(InAccount::new(account, m.thrid)))
        .collect();
    // One for each thread, about its newest message.
    let mut notes: Vec<Note> = Vec::new();
    for m in &wanted {
        let id = note_id(account, m.thrid);
        notes.retain(|n| n.id != id);
        let (title, body) = match show {
            true if m.subject.trim().is_empty() => (sender_text(&m.from), "(no subject)".into()),
            true => (sender_text(&m.from), m.subject.clone()),
            false => (APP.into(), "New mail".into()),
        };
        notes.push(Note {
            id,
            title,
            subtitle: None,
            body,
        });
    }
    if notes.len() > MOST_AT_ONCE {
        return vec![Note {
            id: note_id(account, SUMMARY),
            title: APP.into(),
            subtitle: None,
            body: format!("{} new messages", wanted.len()),
        }];
    }
    notes
}

fn send_failed_note(account: AccountNo, draft_id: i64) -> Note {
    Note {
        id: note_id(account, format!("{SEND_FAILED}{draft_id}")),
        title: "Message not sent".into(),
        subtitle: None,
        body: "The mail server refused it. The message is back in Drafts.".into(),
    }
}

fn signed_out_note(account: AccountNo) -> Note {
    Note {
        id: note_id(account, SIGNED_OUT),
        title: "Sign-in expired".into(),
        subtitle: None,
        body: "Sign in again to get new mail.".into(),
    }
}

/// The address that a notification of `account` shows: `None` with one account
/// only, where there is nothing to tell apart.
pub fn shown_address(state: &AppState, account: AccountNo) -> Option<String> {
    let all = accounts::list(state.data_dir());
    let several = all.len() > 1;
    let (_, email) = all.into_iter().find(|(number, _)| *number == account)?;
    several.then_some(email)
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
struct Notifier(mpsc::Sender<(AccountNo, Event)>);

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
        let mut signed_out = BTreeMap::new();
        for (account, event) in rx {
            if let Event::SignedOut(now) = event
                && signed_out.insert(account, now) == Some(now)
            {
                continue;
            }
            handle(&app, account, event);
        }
    });
}

/// Asks for permission, if notifications are on.
pub fn ask(app: &AppHandle) {
    if app.try_state::<Notifier>().is_some() && app.state::<SettingsFile>().get().notifications {
        notifications::ask();
    }
}

/// Takes an event of `account` on its way to the window.
pub fn follow(app: &AppHandle, account: AccountNo, event: &Outgoing) {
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
    let _ = notifier.0.send((account, event));
}

fn handle(app: &AppHandle, account: AccountNo, event: Event) {
    let settings = app.state::<SettingsFile>().get();
    let service = app.state::<AppState>().service(account);
    let mut notes = match event {
        Event::ThreadsChanged(ids) => {
            if let Some(svc) = service {
                withdraw_read(&svc, &ids);
            }
            return;
        }
        Event::SignedOut(false) => {
            let gone: Vec<String> = notifications::delivered()
                .into_iter()
                .filter(|id| parts_of(id) == (account, SIGNED_OUT))
                .collect();
            return notifications::withdraw(&gone);
        }
        _ if !settings.notifications => return,
        Event::SignedOut(true) => vec![signed_out_note(account)],
        Event::SendFailed(draft_id) => vec![send_failed_note(account, draft_id)],
        Event::NewMail(ids) => {
            let Some(svc) = service else { return };
            let new = match svc.inbox_messages(&ids) {
                Ok(new) => new,
                Err(e) => {
                    return tracing::warn!(class = e.class(), "no notification: database not read");
                }
            };
            let show = settings.show_sender_and_subject;
            mail_notes(&new, (account, svc.email()), thread_in_sight(app), show)
        }
    };
    if notes.is_empty() {
        return;
    }
    let address = shown_address(&app.state::<AppState>(), account);
    for note in &mut notes {
        note.subtitle.clone_from(&address);
        notifications::post(note, settings.notification_sound);
    }
}

/// Withdraws every notification of an account that was removed.
pub fn withdraw_all(account: AccountNo) {
    if !notifications::available() {
        return;
    }
    let mut ids = notifications::delivered();
    ids.retain(|id| parts_of(id).0 == account);
    if !ids.is_empty() {
        notifications::withdraw(&ids);
    }
}

/// The open thread, if the window has the focus.
fn thread_in_sight(app: &AppHandle) -> Option<MailId> {
    let window = app.get_webview_window("main")?;
    let focused = window.is_focused().unwrap_or(false);
    app.state::<AppState>().open_thread().filter(|_| focused)
}

/// Those of `delivered` that are about mail of `account`: each with its
/// thread, or `None` for the summary.
fn mail_notes_of(account: AccountNo, delivered: Vec<String>) -> Vec<(String, Option<u64>)> {
    let about = |id: String| {
        let (of, name) = parts_of(&id);
        let thread = name.parse().ok();
        (of == account && (name == SUMMARY || thread.is_some())).then_some((id, thread))
    };
    delivered.into_iter().filter_map(about).collect()
}

/// Withdraws the notifications of the `changed` threads (empty: of all) that
/// have no unread mail in Primary any more. Those of other accounts stay.
fn withdraw_read(svc: &Service, changed: &[u64]) {
    let mut notes = mail_notes_of(svc.number(), notifications::delivered());
    notes.retain(|(_, thread)| thread.is_none_or(|t| changed.is_empty() || changed.contains(&t)));
    let threads: Vec<u64> = notes.iter().filter_map(|(_, thread)| *thread).collect();
    // On an error the notifications stay: better one too many.
    let Ok(unread) = svc.unread_of(PRIMARY, &threads) else {
        return;
    };
    let gone: Vec<String> = notes
        .into_iter()
        .filter(|(_, thread)| match thread {
            Some(t) => !unread.contains(t),
            None => svc.unread_threads(PRIMARY).is_ok_and(|n| n == 0),
        })
        .map(|(id, _)| id)
        .collect();
    if !gone.is_empty() {
        notifications::withdraw(&gone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: (AccountNo, &str) = (AccountNo::FIRST, "me@example.com");

    fn second() -> AccountNo {
        AccountNo::new(2).unwrap()
    }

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
            subtitle: None,
            body: body.into(),
        }
    }

    #[test]
    fn shows_sender_and_subject() {
        assert_eq!(
            mail_notes(&[mail(7)], ME, None, true),
            [note("1-7", "Alice", "Subject 7")]
        );
    }

    #[test]
    fn names_neither_when_the_setting_is_off() {
        let mut m = mail(7);
        m.subject = String::new();
        assert_eq!(
            mail_notes(&[m], ME, None, false),
            [note("1-7", "Roligmail", "New mail")]
        );
    }

    #[test]
    fn falls_back_to_the_address_and_to_no_subject() {
        let mut m = mail(7);
        m.from.name = None;
        m.subject = " ".into();
        assert_eq!(
            mail_notes(std::slice::from_ref(&m), ME, None, true),
            [note("1-7", "alice@example.com", "(no subject)")]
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
        let notes = mail_notes(&[mail(1), mail(2)], ME, Some(InAccount::new(ME.0, 1)), true);
        assert_eq!(notes, [note("1-2", "Alice", "Subject 2")]);
        // The same id in another account is another thread.
        let other = Some(InAccount::new(second(), 1));
        assert_eq!(mail_notes(&[mail(1)], ME, other, true).len(), 1);
    }

    #[test]
    fn one_thread_gives_one_notification_about_its_newest_mail() {
        let mut newer = mail(1);
        newer.subject = "Newer".into();
        assert_eq!(
            mail_notes(&[mail(1), newer], ME, None, true),
            [note("1-1", "Alice", "Newer")]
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
            [note("1-new-mail", "Roligmail", "5 new messages")]
        );
    }

    #[test]
    fn ids_lead_back_to_their_target() {
        for account in [AccountNo::FIRST, second()] {
            let notes = mail_notes(&[mail(u64::MAX)], (account, "me@x.no"), None, true);
            let thread = Target::Thread(InAccount::new(account, u64::MAX));
            assert_eq!(target_of(&notes[0].id), Some(thread));
            assert_eq!(
                target_of(&note_id(account, SUMMARY)),
                Some(Target::Primary(account))
            );
            let alone = Some(Target::Account(account));
            assert_eq!(target_of(&signed_out_note(account).id), alone);
            assert_eq!(target_of(&send_failed_note(account, 4).id), alone);
        }
    }

    #[test]
    fn ids_of_an_older_version_are_of_the_first_account() {
        let thread = Target::Thread(InAccount::new(AccountNo::FIRST, 7));
        assert_eq!(target_of("7"), Some(thread));
        for name in [SUMMARY, SIGNED_OUT, "send-failed-4"] {
            assert_eq!(parts_of(name), (AccountNo::FIRST, name));
        }
    }

    #[test]
    fn reading_mail_reaches_only_the_notifications_of_its_account() {
        let delivered = || {
            ["7", "1-8", "2-7", "new-mail", "2-new-mail", "2-signed-out"]
                .map(String::from)
                .to_vec()
        };
        let of = |account| mail_notes_of(account, delivered());
        let first = [("7", Some(7)), ("1-8", Some(8)), ("new-mail", None)];
        assert_eq!(of(ME.0), first.map(|(id, t)| (id.to_owned(), t)));
        let other = [("2-7", Some(7)), ("2-new-mail", None)];
        assert_eq!(of(second()), other.map(|(id, t)| (id.to_owned(), t)));
    }

    /// `cargo test` does not run from a bundle.
    #[test]
    fn off_outside_a_bundle() {
        assert!(!notifications::available());
    }
}
