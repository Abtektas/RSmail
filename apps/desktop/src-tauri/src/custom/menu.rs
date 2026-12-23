//! The "Commands" menu of the menu bar: the command list and the user's own
//! commands. Its keys also work while a mail has the focus, where the window
//! sees no key.

use super::commands::Command;
use crate::tray;
use std::sync::Mutex;
use tauri::menu::{IsMenuItem, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, Wry};

const LIST: &str = "command-list";
/// Before the id of a command, so no id is that of another menu item.
const OWN: &str = "own-command:";

/// The menu and what it shows.
struct Shown {
    menu: Submenu<Wry>,
    commands: Mutex<Vec<Command>>,
}

/// Adds the menu. The window fills it when it reads the commands.
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let list = MenuItem::with_id(app, LIST, "Show Commands…", true, Some("cmd+shift+p"))?;
    let menu = Submenu::with_items(app, "Commands", true, &[&list])?;
    if let Some(bar) = app.menu() {
        // Window and Help stay last, as in every app.
        let last = bar.items()?.len().saturating_sub(2);
        bar.insert(&menu, last)?;
    }
    app.manage(Shown {
        menu,
        commands: Mutex::default(),
    });
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        let own = id.strip_prefix(OWN);
        if own.is_none() && id != LIST {
            return;
        }
        tray::show_window(app);
        let _ = app.emit_to("main", "menu-command", own);
    });
    Ok(())
}

/// Shows these commands. Leaves an unchanged menu alone, as it may be open.
pub fn show(app: &AppHandle, commands: &[Command]) -> tauri::Result<()> {
    let Some(shown) = app.try_state::<Shown>() else {
        return Ok(());
    };
    let mut now = shown.commands.lock().unwrap();
    if *now == commands {
        return Ok(());
    }
    while shown.menu.items()?.len() > 1 {
        shown.menu.remove_at(1)?;
    }
    now.clear();
    let line = PredefinedMenuItem::separator(app)?;
    let own = commands.iter().map(|c| {
        // A single `&` would underline the next letter.
        let title = c.title.replace('&', "&&");
        MenuItem::with_id(app, format!("{OWN}{}", c.id), title, true, c.key.as_deref())
    });
    let own = own.collect::<tauri::Result<Vec<_>>>()?;
    if !own.is_empty() {
        shown.menu.append(&line)?;
    }
    for item in &own {
        shown.menu.append(item as &dyn IsMenuItem<Wry>)?;
    }
    *now = commands.to_vec();
    Ok(())
}
