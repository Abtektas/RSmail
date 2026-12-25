//! Waking from sleep and the user's language on Linux, and what macOS needs
//! and Linux does not.

use std::io;
use std::path::Path;
use zbus::blocking::{Connection, Proxy};

/// Linux does not slow down an app whose window is hidden.
pub fn prevent_app_nap() {}

/// The window hides from full screen at once, so nothing waits for this.
pub fn on_fullscreen_enter(_: impl Fn() + Send + Sync + 'static) {}

/// As [`on_fullscreen_enter`].
pub fn on_fullscreen_exit(_: impl Fn() + Send + Sync + 'static) {}

/// Calls `f` each time the computer has woken from sleep, as systemd-logind
/// tells it. Without logind the next sync comes with its timer.
pub fn on_wake(f: impl Fn() + Send + Sync + 'static) {
    std::thread::spawn(move || {
        if follow_sleep(f).is_err() {
            tracing::info!("no news of sleep: systemd-logind did not answer");
        }
    });
}

fn follow_sleep(f: impl Fn()) -> zbus::Result<()> {
    let login = Proxy::new(
        &Connection::system()?,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    for signal in login.receive_signal("PrepareForSleep")? {
        // `true` before the sleep, `false` after it.
        if signal.body().deserialize::<bool>() == Ok(false) {
            f();
        }
    }
    Ok(())
}

/// Linux has no such mark. A file written here is not executable, and
/// `commands::is_risky` asks before one that may do more than show something.
pub fn set_quarantine(_: &Path) -> io::Result<()> {
    Ok(())
}

/// The language of the user's messages, such as `nb-NO`.
pub fn language() -> Option<String> {
    language_of(|name| std::env::var(name).ok())
}

/// The first of these that is set decides, as in `setlocale(3)`.
fn language_of(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| var(name).filter(|v| !v.is_empty()))?;
    // `nb_NO.UTF-8@euro`
    let name = locale.split(['.', '@']).next()?;
    (!matches!(name, "C" | "POSIX")).then(|| name.replace('_', "-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_locale_gives_the_language() {
        let of = |set: &[(&str, &str)]| {
            language_of(|name| {
                let found = set.iter().find(|(n, _)| *n == name);
                found.map(|(_, v)| (*v).to_owned())
            })
        };
        assert_eq!(of(&[("LANG", "nb_NO.UTF-8")]).as_deref(), Some("nb-NO"));
        assert_eq!(of(&[("LANG", "tr")]).as_deref(), Some("tr"));
        let both = [("LANG", "nb_NO.UTF-8"), ("LC_ALL", "de_DE@euro")];
        assert_eq!(of(&both).as_deref(), Some("de-DE"));
        let empty = [("LC_ALL", ""), ("LANG", "en_US.UTF-8")];
        assert_eq!(of(&empty).as_deref(), Some("en-US"));
        assert_eq!(of(&[("LANG", "C.UTF-8")]), None);
        assert_eq!(of(&[]), None);
    }
}
