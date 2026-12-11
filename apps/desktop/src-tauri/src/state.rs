//! The one `MailService` of the app and its sync task.

use crate::dto;
use crate::events::{Outgoing, forward};
use rsmail_core::CoreError;
use rsmail_core::gmail::GmailSession;
use rsmail_core::service::MailService;
use rsmail_core::sync::scheduler::SchedulerHandle;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter};

pub type Service = MailService<GmailSession>;

#[derive(Default)]
pub struct AppState {
    svc: RwLock<Option<Arc<Service>>>,
    sync: Mutex<Option<SchedulerHandle>>,
    /// The event may fire before the window listens; `health` reports it too.
    busy: AtomicBool,
}

impl AppState {
    pub fn service(&self) -> Option<Arc<Service>> {
        self.svc.read().unwrap().clone()
    }

    pub fn sync_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// Installs the signed-in service, forwards its events and starts sync.
    pub fn start(&self, app: &AppHandle, svc: Service) {
        // Sync spawns tokio tasks; setup() runs outside the runtime.
        let _rt = tauri::async_runtime::handle().inner().enter();
        let svc = Arc::new(svc);
        let rx = svc.subscribe();
        let window = app.clone();
        tauri::async_runtime::spawn(forward(rx, move |o| emit(&window, o)));
        match svc.start_sync() {
            Ok(h) => *self.sync.lock().unwrap() = Some(h),
            Err(CoreError::SyncBusy) => {
                self.busy.store(true, Ordering::Relaxed);
                let _ = app.emit("sync-busy", json!({}));
            }
            Err(e) => eprintln!("sync did not start: {e}"),
        }
        *self.svc.write().unwrap() = Some(svc);
    }
}

fn emit(app: &AppHandle, o: Outgoing) {
    let _ = match o {
        Outgoing::ThreadsChanged(v) => app.emit("threads-changed", json!({ "ids": dto::ids(&v) })),
        Outgoing::NewMail(v) => app.emit("new-mail", json!({ "ids": dto::ids(&v) })),
        Outgoing::SyncStatus(h) => app.emit("sync-status", dto::Health::from(h)),
        Outgoing::AuthRequired => app.emit("auth-required", json!({})),
    };
}
