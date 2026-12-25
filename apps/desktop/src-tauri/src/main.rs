// Prevents an extra console window on Windows in release; harmless on macOS.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod account_tests;
mod autostart;
mod commands;
mod custom;
mod dto;
mod events;
mod logging;
mod notify;
mod platform;
mod preferences;
mod scheme;
mod settings;
mod smime;
mod state;
mod summary;
mod translation;
mod tray;
mod update;
mod window_state;
mod work;

use roligmail_core::accounts;
use roligmail_core::service::{MailService, default_data_dir};
use state::AppState;
use tauri::{DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};

/// Process start, for the cold-start line in the log.
pub static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn main() {
    STARTED.get_or_init(std::time::Instant::now);
    // An update asks the new version this, see `update::check`.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == update::VERSION)
    {
        return println!("{}", roligmail_core::VERSION);
    }
    logging::start();
    let mut context = tauri::generate_context!();
    // A login start shows no window. Set before the window is made, so it
    // never flashes; a normal start keeps the configured visible window.
    if autostart::starts_hidden(std::env::args_os()) {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
        }
    }
    let app = tauri::Builder::default()
        // Must be the first plugin: a second start exits here, before it
        // opens the mail database.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !autostart::starts_hidden(args) {
                tray::show_window(app);
            }
        }))
        .plugin(
            // No JS opener: links open only through `commands::open_link`,
            // after the user confirms them.
            tauri_plugin_opener::Builder::default()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        // Used from Rust only; the frontend has no capability for it.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![autostart::HIDDEN]),
        ))
        // Used from Rust only, as above.
        .plugin(window_state::plugin())
        .manage(AppState::new(
            // Without a home directory nothing can be opened or added.
            default_data_dir().unwrap_or_else(|_| "/var/empty".into()),
        ))
        .manage(summary::Summaries::default())
        .manage(translation::Translations::default())
        .manage(update::Updates::default())
        .manage(custom::UserCommands::new(
            // Without a home directory there are no files to read.
            default_data_dir().unwrap_or_else(|_| "/var/empty".into()),
        ))
        .register_asynchronous_uri_scheme_protocol("mail", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let uri = request.uri().to_string();
            let range = request
                .headers()
                .get("range")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            tauri::async_runtime::spawn(async move {
                let state = app.state::<AppState>();
                let response = scheme::serve(&state, &uri, range.as_deref()).await;
                responder.respond(response);
            });
        })
        .on_window_event(|window, event| {
            // Runs before the window can ask to attach the files.
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                window.state::<AppState>().set_dropped(paths.clone());
            }
            // Closing only hides: sync goes on. The menus quit.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                api.prevent_close();
                tray::hide_window(window);
            }
        })
        .setup(|app| {
            // A second start has already quit.
            tracing::info!(version = roligmail_core::VERSION, "Roligmail started");
            std::thread::spawn(update::clean_up);
            platform::system::prevent_app_nap();
            let handle = app.handle().clone();
            platform::system::on_wake(move || {
                handle.state::<AppState>().wake();
            });
            tray::hide_after_fullscreen(app.handle());
            window_state::watch_fullscreen(app.handle());
            let handle = app.handle().clone();
            platform::quit::hold(app.handle(), move || {
                let _ = handle.emit_to("main", "save-now", ());
            });
            tray::setup(app.handle())?;
            custom::menu::setup(app.handle())?;
            let settings = app.state::<settings::SettingsFile>().get();
            settings.appearance.apply(app.handle());
            // Signed in before: open each mailbox and sync. Without any
            // the window shows the sign-in screen.
            match default_data_dir() {
                Ok(dir) => {
                    let left = dir.clone();
                    std::thread::spawn(move || accounts::finish_removals(&left));
                    for number in accounts::numbers(&dir) {
                        match MailService::open_account(&dir, number) {
                            Ok(svc) => app.state::<AppState>().start(app.handle(), svc),
                            // The other accounts still open.
                            Err(e) => {
                                tracing::warn!(class = e.class(), %number, "no mailbox opened")
                            }
                        }
                    }
                }
                Err(e) => tracing::warn!(class = e.class(), "no mailbox opened"),
            }
            tray::refresh(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::accounts,
            commands::unsent,
            commands::remove_account,
            commands::sign_in,
            commands::sign_in_ways,
            commands::sign_in_app_password,
            commands::sign_in_microsoft,
            commands::health,
            commands::unread_counts,
            commands::list_threads,
            commands::get_thread,
            commands::act,
            commands::star,
            commands::undo,
            commands::mark_read,
            commands::load_body,
            commands::allow_sender,
            commands::open_link,
            commands::open_attachment,
            commands::save_attachment,
            commands::search_local,
            commands::search_server,
            commands::save_draft,
            commands::move_draft,
            commands::get_draft,
            commands::list_drafts,
            commands::discard_draft,
            commands::draft_closed,
            commands::quit_ready,
            commands::draft_of_message,
            commands::add_inline_image,
            commands::new_reply,
            commands::new_forward,
            commands::attach_files,
            commands::pick_attachments,
            commands::send,
            commands::cancel_send,
            commands::address_suggestions,
            commands::thread_open,
            commands::take_target,
            commands::diagnostics,
            commands::sync_now,
            commands::show_log_file,
            commands::open_notification_settings,
            smime::card_library,
            smime::choose_card_library,
            smime::reset_card_library,
            smime::card_certificates,
            smime::open_encrypted,
            smime::trust_signer,
            smime::correspondents,
            smime::forget_correspondent,
            smime::add_certificate,
            summary::summary,
            summary::summarize,
            summary::stop_summary,
            translation::translation_offer,
            translation::translate,
            translation::stop_translation,
            translation::translation_settings,
            translation::installed_languages,
            translation::open_language_settings,
            update::new_version,
            update::install_update,
            preferences::settings,
            preferences::change_settings,
            preferences::set_open_at_login,
            preferences::notification_permission,
            preferences::summary_model,
            preferences::open_model_settings,
            preferences::allowed_senders,
            preferences::forget_sender,
            preferences::storage,
            preferences::clear_kept,
            preferences::show_data_folder,
            custom::window::user_commands,
            custom::window::run_user_command,
            custom::window::cancel_user_command,
            custom::window::user_theme,
            custom::window::show_custom_folder,
        ])
        .build(context)
        .expect("error while running Roligmail");
    // Before the app launches: `setup` runs too late for the first click.
    notify::setup(app.handle());
    app.run(|app, event| match event {
        // A click on the Dock icon.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => tray::show_window(app),
        RunEvent::Exit => {
            window_state::quit(app);
            update::finish(app);
        }
        _ => {}
    });
}
