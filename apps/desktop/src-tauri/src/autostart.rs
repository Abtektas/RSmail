//! "Open at login": the LaunchAgent of `tauri-plugin-autostart`, and the
//! start it makes, which shows no window.
//!
//! The login item itself is the stored state; `settings.json` has no copy.

use std::ffi::OsString;
use std::path::Path;
use tauri::AppHandle;
use tauri::menu::CheckMenuItem;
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

/// A `tauri dev` build is not in a bundle. It must not touch the login item,
/// which has the same name as the one of the installed app.
pub fn running_from_bundle() -> bool {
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

/// Follows a click on the check item, which has already flipped its mark.
/// The mark then shows the real state, also when the change failed.
pub fn clicked(app: &AppHandle, item: &CheckMenuItem<tauri::Wry>) {
    let Ok(on) = item.is_checked() else { return };
    let login = app.autolaunch();
    let done = if on { login.enable() } else { login.disable() };
    if done.is_err() {
        tracing::warn!(on, "login item not changed");
    }
    let _ = item.set_checked(login.is_enabled().unwrap_or(!on));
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
