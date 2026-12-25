//! The menu bar item, the Dock badge and showing the hidden window.
//!
//! Counts and the warning look follow the events the window gets, so they
//! work while the window is hidden.

use crate::autostart;
use crate::notify::Target;
use crate::platform::system::on_fullscreen_exit;
use crate::preferences::{self, Change};
use crate::settings::{self, SettingsFile};
use crate::state::AppState;
use roligmail_core::accounts::AccountNo;
use roligmail_core::service::default_data_dir;
use roligmail_core::store::{Category, View};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Listener, Manager, Window, Wry};

const TRAY: &str = "main";
/// Also in the menu bar on Linux: Tauri gives this handler every menu event.
pub const QUIT: &str = "quit";

/// The window was closed in fullscreen and is hidden once it has left it.
static HIDE_AFTER_FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Hides the window. A fullscreen window leaves fullscreen first: hidden
/// at once, it would leave its Space behind, empty and black.
pub fn hide_window(window: &Window) {
    if cfg!(target_os = "macos") && window.is_fullscreen().unwrap_or(false) {
        HIDE_AFTER_FULLSCREEN.store(true, Ordering::Relaxed);
        let _ = window.set_fullscreen(false);
    } else {
        let _ = window.hide();
    }
}

/// Ends what [`hide_window`] began. Tauri's `is_fullscreen` is no help: it is
/// false as soon as leaving is asked for, and a window hidden before the
/// animation has ended comes back. Call once, on the main thread.
pub fn hide_after_fullscreen(app: &AppHandle) {
    let app = app.clone();
    on_fullscreen_exit(move || {
        if !HIDE_AFTER_FULLSCREEN.swap(false, Ordering::Relaxed) {
            return;
        }
        // Not from here: the window still handles the end of fullscreen.
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.hide();
            }
        });
    });
}

/// Shows and focuses the window, also from hidden or minimised.
pub fn show_window(app: &AppHandle) {
    HIDE_AFTER_FULLSCREEN.store(false, Ordering::Relaxed);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Tray title and Dock badge: the unread count, nothing at 0.
fn count_text(unread: u32) -> Option<String> {
    (unread > 0).then(|| unread.to_string())
}

/// What the warning look depends on, for each account.
#[derive(Default)]
struct Status(BTreeMap<AccountNo, Trouble>);

#[derive(Default)]
struct Trouble {
    problem: bool,
    warning: bool,
    busy: bool,
}

impl Status {
    /// The payload of an event, and what is known of the account it names.
    fn read(&mut self, payload: &str) -> Option<(Value, &mut Trouble)> {
        let v: Value = serde_json::from_str(payload).ok()?;
        let account = AccountNo::deserialize(&v["account"]).ok()?;
        Some((v, self.0.entry(account).or_default()))
    }

    /// Takes the payload of a `sync-status` event.
    fn sync_status(&mut self, payload: &str) {
        if let Some((v, of)) = self.read(payload) {
            of.problem = !v["problem"].is_null();
            of.warning = !v["warning"].is_null();
        }
    }

    /// Takes the payload of a `sync-busy` event.
    fn sync_busy(&mut self, payload: &str) {
        if let Some((v, of)) = self.read(payload) {
            of.busy = v["busy"] == true;
        }
    }

    fn warns(&self) -> bool {
        self.0.values().any(|t| t.problem || t.warning || t.busy)
    }
}

const SIZE: u32 = 36;

/// macOS recolours a template image, which is black on clear. A panel of Linux
/// shows it as it is, and can be light or dark: grey is seen on both.
const INK: u8 = if cfg!(target_os = "macos") { 0 } else { 0x88 };

/// A template image: an envelope, or a warning triangle.
/// Drawn here so that no image decoder is needed.
fn icon(warns: bool) -> Image<'static> {
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let on = if warns {
                triangle(x, y)
            } else {
                envelope(x, y)
            };
            rgba.extend_from_slice(&[INK, INK, INK, if on { 255 } else { 0 }]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

fn envelope(x: i32, y: i32) -> bool {
    let inside = (3..33).contains(&x) && (7..29).contains(&y);
    let border = !((6..30).contains(&x) && (10..26).contains(&y));
    // The flap: two diagonals from the top corners to the middle.
    let from_side = (x - 3).min(32 - x);
    let flap = (y - (8 + from_side * 3 / 4)).abs() <= 1;
    inside && (border || flap)
}

fn triangle(x: i32, y: i32) -> bool {
    let half = (y - 3) / 2 + 1;
    let inside = (4..33).contains(&y) && (18 - half..18 + half).contains(&x);
    let mark = (16..20).contains(&x) && ((13..23).contains(&y) || (26..30).contains(&y));
    inside && !mark
}

/// Shows the unread count of all accounts in the tray and the Dock.
pub fn refresh(app: &AppHandle) {
    update(app, |_| {});
}

/// Applies `change` and redraws. The count is read off the main thread: on
/// a large mailbox the first one after a start takes a good part of a
/// second. The tray itself may only be touched on the main thread.
fn update(app: &AppHandle, change: impl FnOnce(&mut Status)) {
    change(&mut app.state::<Mutex<Status>>().lock().unwrap());
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // One at a time, so an older count cannot replace a newer one.
        static ORDER: Mutex<()> = Mutex::new(());
        let _order = ORDER.lock().unwrap();
        let state = app.state::<AppState>();
        let services = state.services();
        let unread = services
            .iter()
            .filter_map(|s| s.unread_threads(View::Inbox(Category::Primary)).ok())
            .sum::<u32>();
        let text = count_text(unread);
        let warns = {
            let known = state.numbers();
            let status = app.state::<Mutex<Status>>();
            let mut status = status.lock().unwrap();
            // The trouble of an account ends with its removal.
            status.0.retain(|account, _| known.contains(account));
            status.warns()
        };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = handle.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                let _ = w.set_badge_label(text.clone());
                #[cfg(not(target_os = "macos"))]
                let _ = w.set_badge_count((unread > 0).then_some(unread.into()));
            }
            if let Some(tray) = handle.tray_by_id(TRAY) {
                let _ = tray.set_icon_templated(Some(icon(warns)));
                let _ = tray.set_title(text);
            }
        });
    });
}

/// The check items, which show settings that Settings can change too.
struct Checks {
    notifications: CheckMenuItem<Wry>,
    sender: CheckMenuItem<Wry>,
    login: CheckMenuItem<Wry>,
}

/// Sets the marks to what holds now, also when a change failed.
pub fn show_settings(app: &AppHandle) {
    let now = app.state::<SettingsFile>().get();
    let checks = app.state::<Checks>();
    let _ = checks.notifications.set_checked(now.notifications);
    let _ = checks.sender.set_checked(now.show_sender_and_subject);
    let _ = checks.login.set_checked(autostart::is_on(app));
}

/// Builds the tray and follows the events. Call before sync starts, so no
/// event is missed, and [`refresh`] after it.
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let file = SettingsFile::open(default_data_dir().ok().map(|d| d.join(settings::FILE)));
    let now = file.get();
    app.manage(file);

    let open = MenuItem::with_id(app, "open", "Open Roligmail", true, None::<&str>)?;
    let notifications = CheckMenuItem::with_id(
        app,
        "notifications",
        "Notifications",
        true,
        now.notifications,
        None::<&str>,
    )?;
    let sender = CheckMenuItem::with_id(
        app,
        "show_sender",
        "Show sender and subject",
        true,
        now.show_sender_and_subject,
        None::<&str>,
    )?;
    autostart::register_again(app);
    // Outside a bundle it shows the state but cannot change it.
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Open at login",
        autostart::running_from_bundle(),
        autostart::is_on(app),
        None::<&str>,
    )?;
    let diagnostics = MenuItem::with_id(app, "diagnostics", "Diagnostics", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, "Quit Roligmail", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &notifications,
            &sender,
            &login,
            &PredefinedMenuItem::separator(app)?,
            &diagnostics,
            &quit,
        ],
    )?;
    app.manage(Checks {
        notifications,
        sender,
        login,
    });
    TrayIconBuilder::with_id(TRAY)
        .icon_templated(icon(false))
        .tooltip("Roligmail")
        .menu(&menu)
        .on_menu_event(|app, event| {
            // The click has already flipped the mark.
            let checks = app.state::<Checks>();
            let change = match event.id().as_ref() {
                "open" => return show_window(app),
                "diagnostics" => {
                    app.state::<AppState>().set_target(Target::Diagnostics);
                    show_window(app);
                    let _ = app.emit("open-target", ());
                    return;
                }
                QUIT => {
                    return crate::platform::quit::quit(app);
                }
                "login" => {
                    if let Ok(on) = checks.login.is_checked() {
                        let _ = preferences::set_open_at_login(app.clone(), on);
                    }
                    return;
                }
                "notifications" => Change {
                    notifications: checks.notifications.is_checked().ok(),
                    ..Change::default()
                },
                "show_sender" => Change {
                    show_sender_and_subject: checks.sender.is_checked().ok(),
                    ..Change::default()
                },
                _ => return,
            };
            let _ = preferences::change(app, change);
        })
        .build(app)?;

    app.manage(Mutex::new(Status::default()));
    let a = app.clone();
    app.listen_any("threads-changed", move |_| refresh(&a));
    let a = app.clone();
    app.listen_any("sync-status", move |e| {
        update(&a, |st| st.sync_status(e.payload()))
    });
    let a = app.clone();
    app.listen_any("sync-busy", move |e| {
        update(&a, |st| st.sync_busy(e.payload()))
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_is_shown_only_above_zero() {
        assert_eq!(count_text(0), None);
        assert_eq!(count_text(1).as_deref(), Some("1"));
        assert_eq!(count_text(1234).as_deref(), Some("1234"));
    }

    #[test]
    fn warns_while_sync_has_a_problem_a_warning_or_is_busy() {
        let mut s = Status::default();
        assert!(!s.warns());
        s.sync_status(r#"{"account":1,"warning":null,"problem":{"kind":"signed_out"}}"#);
        assert!(s.warns());
        s.sync_status(r#"{"account":1,"warning":"Never synced","problem":null}"#);
        assert!(s.warns());
        s.sync_status(r#"{"account":1,"warning":null,"problem":null}"#);
        assert!(!s.warns());
        s.sync_busy(r#"{"account":1,"busy":true}"#);
        s.sync_status(r#"{"account":1,"warning":null,"problem":null}"#);
        assert!(s.warns(), "a status does not end the busy lock");
        s.sync_busy(r#"{"account":1,"busy":false}"#);
        assert!(!s.warns());
    }

    #[test]
    fn an_account_that_syncs_does_not_hide_the_trouble_of_another() {
        let mut s = Status::default();
        s.sync_status(r#"{"account":2,"warning":null,"problem":{"kind":"signed_out"}}"#);
        s.sync_status(r#"{"account":1,"warning":null,"problem":null}"#);
        assert!(s.warns());
        s.sync_status(r#"{"account":2,"warning":null,"problem":null}"#);
        assert!(!s.warns());
    }

    #[test]
    fn the_two_icons_differ() {
        let (plain, warning) = (icon(false), icon(true));
        assert_eq!(plain.rgba().len(), (SIZE * SIZE * 4) as usize);
        assert_ne!(plain.rgba(), warning.rgba());
    }
}
