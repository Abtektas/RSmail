// Prevents an extra console window on Windows in release; harmless on macOS.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod dto;
mod events;
mod state;

use rsmail_core::service::{MailService, default_data_dir};
use state::AppState;
use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .setup(|app| {
            // Signed in before: open the mailbox and sync. Otherwise the
            // window shows the sign-in screen.
            if let Ok(svc) = default_data_dir().and_then(|d| MailService::open(&d)) {
                app.state::<AppState>().start(app.handle(), svc);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::account,
            commands::sign_in,
            commands::health,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RSmail");
}
