//! "Open at login": the LaunchAgent, on Linux the autostart entry, of `tauri-plugin-autostart`, and the
//! start it makes, which shows no window.
//!
//! The login item itself is the stored state; `settings.json` has no copy.

use crate::commands::{CmdResult, err};
use std::ffi::OsString;
use std::path::Path;
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

/// The argument the login item starts the app with.
pub const HIDDEN: &str = "--hidden";

/// `args` as `std::env::args_os` gives them, the program first.
pub fn starts_hidden(args: impl IntoIterator<Item = impl Into<OsString>>) -> bool {
    args.into_iter().skip(1).any(|a| a.into() == HIDDEN)
}

/// Whether `exe` is `<name>.app/Contents/MacOS/<exe>`.
fn in_bundle(exe: &Path) -> bool {
    let mut up = exe.ancestors().skip(1);
    up.next().is_some_and(|d| d.ends_with("MacOS"))
        && up.next().is_some_and(|d| d.ends_with("Contents"))
        && up
            .next()
            .is_some_and(|d| d.extension().is_some_and(|e| e == "app"))
}

/// Whether this is the installed app. Linux has no bundle: every release build
/// counts there.
///
/// A `tauri dev` build is not in a bundle. It must not touch the login item,
/// which has the same name as the one of the installed app.
pub fn running_from_bundle() -> bool {
    if cfg!(not(target_os = "macos")) {
        return !tauri::is_dev();
    }
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .is_ok_and(|p| in_bundle(&p))
}

/// The login item stores the path of the executable. If it is on, writes it
/// again, so that it follows an app that was moved.
pub fn register_again(app: &AppHandle) {
    let login = app.autolaunch();
    if running_from_bundle() && matches!(login.is_enabled(), Ok(true)) && login.enable().is_err() {
        tracing::warn!("login item not updated");
    }
}

pub fn is_on(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// Adds or removes the login item. Refused outside a bundle.
pub fn set(app: &AppHandle, on: bool) -> CmdResult<()> {
    if !running_from_bundle() {
        return Err("Roligmail does not run from an app bundle".into());
    }
    let login = app.autolaunch();
    let done = if on { login.enable() } else { login.disable() };
    done.map_err(|e| {
        tracing::warn!(on, "login item not changed");
        err(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hidden_argument_starts_hidden() {
        assert!(starts_hidden(["roligmail", "--hidden"]));
        assert!(starts_hidden(["roligmail", "-psn_0_1", "--hidden"]));
        assert!(!starts_hidden(["roligmail"]));
        assert!(!starts_hidden(["roligmail", "--hidden-files"]));
        // The first one is the program, not an argument.
        assert!(!starts_hidden(["--hidden"]));
    }

    #[test]
    fn only_an_executable_of_an_app_bundle_is_in_a_bundle() {
        let yes = |p: &str| in_bundle(Path::new(p));
        assert!(yes(
            "/Applications/Roligmail.app/Contents/MacOS/roligmail-desktop"
        ));
        assert!(yes(
            "/Users/a b/My Mail.app/Contents/MacOS/roligmail-desktop"
        ));
        assert!(!yes("/src/roligmail/target/debug/roligmail-desktop"));
        assert!(!yes("/Applications/Roligmail.app/roligmail-desktop"));
        assert!(!yes("/x/Contents/MacOS/roligmail-desktop"));
        assert!(!yes("/x.app/MacOS/roligmail-desktop"));
    }
}
