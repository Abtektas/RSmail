//! The window's size, position and maximised state over restarts, kept by
//! `tauri-plugin-window-state` in the app's config directory.

use crate::platform::system::on_fullscreen_enter;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_window_state::{AppHandleExt, Builder, StateFlags};

/// Not the visibility: closing hides the window, and a login start must show
/// none. Not full screen: restoring it would show a hidden window.
///
/// Nor the position on Linux: a hidden window has none there, so a quit after
/// closing it would put the next one in a corner. Wayland tells none at all.
const KEPT: StateFlags = {
    let kept = StateFlags::SIZE.union(StateFlags::MAXIMIZED);
    if cfg!(target_os = "macos") {
        kept.union(StateFlags::POSITION)
    } else {
        kept
    }
};

/// The state file as it was when full screen began.
static BEFORE_FULLSCREEN: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Restores the window before `setup` runs and saves it when the app quits.
pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new().with_state_flags(KEPT).build()
}

fn file(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_config_dir().ok()?;
    Some(dir.join(app.filename()))
}

/// The plugin takes a full-screen window for one as large as the screen.
/// Remembers what it was before. Call once, on the main thread.
pub fn watch_fullscreen(app: &AppHandle) {
    let app = app.clone();
    on_fullscreen_enter(move || {
        let saved = app.save_window_state(KEPT).ok();
        let bytes = saved.and_then(|()| std::fs::read(file(&app)?).ok());
        *BEFORE_FULLSCREEN.lock().unwrap() = bytes;
    });
}

/// Puts back the state from before full screen if the app quits in it. Call
/// at `RunEvent::Exit`: the plugin has then written its file.
pub fn quit(app: &AppHandle) {
    let fullscreen = app
        .get_webview_window("main")
        .is_some_and(|w| w.is_fullscreen().unwrap_or(false));
    let before = BEFORE_FULLSCREEN.lock().unwrap().take();
    if let Some(file) = file(app)
        && put_back(&file, before.as_deref(), fullscreen).is_err()
    {
        tracing::warn!("window state not saved");
    }
}

fn put_back(file: &Path, before: Option<&[u8]>, fullscreen: bool) -> io::Result<()> {
    match before {
        Some(bytes) if fullscreen => std::fs::write(file, bytes),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_and_full_screen_are_not_kept() {
        assert!(!KEPT.intersects(StateFlags::VISIBLE | StateFlags::FULLSCREEN));
        assert!(KEPT.contains(StateFlags::SIZE | StateFlags::MAXIMIZED));
        let position = KEPT.contains(StateFlags::POSITION);
        assert_eq!(position, cfg!(target_os = "macos"));
    }

    #[test]
    fn only_a_quit_in_full_screen_puts_the_old_state_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state.json");
        let after = |before: Option<&[u8]>, fullscreen| {
            std::fs::write(&file, "at quit").unwrap();
            put_back(&file, before, fullscreen).unwrap();
            std::fs::read_to_string(&file).unwrap()
        };
        assert_eq!(after(Some(b"before"), true), "before");
        // Full screen was left again, or macOS refused it.
        assert_eq!(after(Some(b"before"), false), "at quit");
        assert_eq!(after(None, true), "at quit");
    }
}
