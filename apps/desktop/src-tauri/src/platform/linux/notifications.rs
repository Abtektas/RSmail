//! The notifications of the desktop (`org.freedesktop.Notifications`).
//!
//! The desktop knows a notification by a number of its own. The ids of
//! [`Note`] are kept here, so those of an earlier run are not known.

pub use super::note::{Note, Permission};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The name of a click on the notification itself, by the specification.
const CLICK: &str = "default";

/// Where the notifications go, once it was reached.
struct Desktop {
    proxy: Proxy<'static>,
    /// It reads the text as markup, so the text of a mail must be escaped.
    markup: bool,
}

/// The shown ones: the id of the note and the number of the desktop.
static SHOWN: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

/// Off under `tauri dev` and in tests, as on macOS.
pub fn available() -> bool {
    !tauri::is_dev()
}

fn connect() -> zbus::Result<Desktop> {
    let proxy = Proxy::new(&Connection::session()?, SERVICE, PATH, SERVICE)?;
    let can: Vec<String> = proxy.call("GetCapabilities", &())?;
    Ok(Desktop {
        proxy,
        markup: can.iter().any(|c| c == "body-markup"),
    })
}

/// `None` as long as the desktop does not answer; the next call tries again.
fn desktop() -> Option<&'static Desktop> {
    static DESKTOP: OnceLock<Desktop> = OnceLock::new();
    if let Some(desktop) = DESKTOP.get() {
        return Some(desktop);
    }
    let desktop = connect().ok()?;
    Some(DESKTOP.get_or_init(|| desktop))
}

/// Calls `f` with the id of each clicked notification.
pub fn on_click(f: impl Fn(String) + Send + Sync + 'static) {
    std::thread::spawn(move || {
        if desktop().is_none_or(|d| follow(d, f).is_err()) {
            tracing::warn!("clicks on notifications are not seen");
        }
    });
}

fn follow(desktop: &Desktop, clicked: impl Fn(String)) -> zbus::Result<()> {
    for signal in desktop.proxy.receive_all_signals()? {
        let header = signal.header();
        let name = header.member().map(|m| m.as_str());
        let body = signal.body();
        match name {
            Some("ActionInvoked") => {
                let Ok((number, CLICK)) = body.deserialize::<(u32, &str)>() else {
                    continue;
                };
                if let Some(id) = id_of(number) {
                    clicked(id);
                }
            }
            Some("NotificationClosed") => {
                if let Ok((number, _why)) = body.deserialize::<(u32, u32)>() {
                    shown(|list| list.retain(|(_, n)| *n != number));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn shown<T>(f: impl FnOnce(&mut Vec<(String, u32)>) -> T) -> T {
    f(&mut SHOWN.lock().unwrap_or_else(PoisonError::into_inner))
}

fn id_of(number: u32) -> Option<String> {
    shown(|list| {
        let found = list.iter().find(|(_, n)| *n == number);
        found.map(|(id, _)| id.clone())
    })
}

/// Linux asks no permission.
pub fn ask() {}

/// Whether a notification can be shown. Waits for the desktop: not for the
/// main thread.
pub fn permission() -> Permission {
    match available() {
        false => Permission::Unavailable,
        true if desktop().is_some() => Permission::Allowed,
        true => Permission::Unknown,
    }
}

pub fn post(note: &Note, sound: bool) {
    let Some(desktop) = desktop() else {
        return tracing::warn!("notification not posted: the desktop did not answer");
    };
    let body = match desktop.markup {
        true => escaped(&text(note)),
        false => text(note),
    };
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("category", "email.arrived".into());
    hints.insert("desktop-entry", "Roligmail".into());
    match sound {
        true => hints.insert("sound-name", "message-new-email".into()),
        false => hints.insert("suppress-sound", true.into()),
    };
    // Locked over the call: a click must find the number.
    let sent = shown(|list| {
        let old = list.iter().find(|(id, _)| *id == note.id);
        let replaces = old.map_or(0, |(_, number)| *number);
        let number: u32 = desktop.proxy.call(
            "Notify",
            &(
                "Roligmail",
                replaces,
                "roligmail-desktop",
                note.title.as_str(),
                body.as_str(),
                [CLICK, "Open"].as_slice(),
                hints,
                -1_i32,
            ),
        )?;
        list.retain(|(id, _)| *id != note.id);
        list.push((note.id.clone(), number));
        Ok::<_, zbus::Error>(())
    });
    if sent.is_err() {
        tracing::warn!("notification not posted");
    }
}

/// Linux has no place for a subtitle: it is the first line of the body.
fn text(note: &Note) -> String {
    match &note.subtitle {
        Some(subtitle) => format!("{subtitle}\n{}", note.body),
        None => note.body.clone(),
    }
}

/// A subject is text of a stranger: it must not become a link or a picture.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The ids of the notifications that were not closed yet.
pub fn delivered() -> Vec<String> {
    shown(|list| list.iter().map(|(id, _)| id.clone()).collect())
}

pub fn withdraw(ids: &[String]) {
    let gone: Vec<u32> = shown(|list| {
        let gone = list.extract_if(.., |(id, _)| ids.contains(id));
        gone.map(|(_, number)| number).collect()
    });
    let Some(desktop) = desktop() else { return };
    for number in gone {
        // An error: the user closed it in the meantime.
        let _ = desktop
            .proxy
            .call::<_, _, ()>("CloseNotification", &(number,));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_is_unavailable_in_a_development_build() {
        assert_eq!(permission(), Permission::Unavailable);
    }

    #[test]
    fn the_account_is_the_first_line() {
        let mut note = Note {
            id: "1-7".into(),
            title: "Alice".into(),
            subtitle: None,
            body: "Hello".into(),
        };
        assert_eq!(text(&note), "Hello");
        note.subtitle = Some("me@example.com".into());
        assert_eq!(text(&note), "me@example.com\nHello");
    }

    #[test]
    fn a_subject_is_not_markup() {
        assert_eq!(
            escaped("<a href=\"https://x.example\">A & B</a>"),
            "&lt;a href=\"https://x.example\"&gt;A &amp; B&lt;/a&gt;"
        );
    }
}
