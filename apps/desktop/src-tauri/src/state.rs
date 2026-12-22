//! The one `MailService` of the app and its sync task.

use crate::dto;
use crate::events::{Outgoing, forward};
use rsmail_core::CoreError;
use rsmail_core::gmail::{GmailSession, Idle, ImapOps};
use rsmail_core::service::MailService;
use rsmail_core::sync::scheduler::SchedulerHandle;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// How often a busy sync lock is tried again.
const SYNC_RETRY: Duration = Duration::from_secs(60);

pub type Service = MailService<GmailSession>;

#[derive(Default)]
pub struct AppState {
    svc: RwLock<Option<Arc<Service>>>,
    sync: Mutex<Option<SchedulerHandle>>,
    /// The event may fire before the window listens; `health` reports it too.
    busy: AtomicBool,
    /// The files of the last drop on the window.
    dropped: Mutex<Vec<PathBuf>>,
}

impl AppState {
    pub fn service(&self) -> Option<Arc<Service>> {
        self.svc.read().unwrap().clone()
    }

    pub fn sync_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// Remembers what the user dropped, as the system reported it.
    pub fn set_dropped(&self, paths: Vec<PathBuf>) {
        *self.dropped.lock().unwrap() = paths;
    }

    /// Whether every path was in the user's last drop.
    pub fn all_dropped(&self, paths: &[PathBuf]) -> bool {
        let dropped = self.dropped.lock().unwrap();
        paths.iter().all(|p| dropped.contains(p))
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
                // Another process (e.g. `mailctl sync`) syncs now; take
                // over once it quits.
                self.busy.store(true, Ordering::Relaxed);
                let _ = app.emit("sync-busy", json!({ "busy": true }));
                let (app, svc) = (app.clone(), svc.clone());
                tauri::async_runtime::spawn(async move {
                    match acquire_sync(&svc, SYNC_RETRY).await {
                        Ok(h) => {
                            let st = app.state::<AppState>();
                            *st.sync.lock().unwrap() = Some(h);
                            st.busy.store(false, Ordering::Relaxed);
                            let _ = app.emit("sync-busy", json!({ "busy": false }));
                        }
                        Err(e) => eprintln!("sync did not start: {e}"),
                    }
                });
            }
            Err(e) => eprintln!("sync did not start: {e}"),
        }
        *self.svc.write().unwrap() = Some(svc);
    }
}

/// Starts sync, trying again every `every` while another process holds
/// the sync lock.
pub async fn acquire_sync<S>(
    svc: &MailService<S>,
    every: Duration,
) -> rsmail_core::Result<SchedulerHandle>
where
    S: ImapOps + Idle + Send + 'static,
{
    loop {
        match svc.start_sync() {
            Err(CoreError::SyncBusy) => tokio::time::sleep(every).await,
            other => return other,
        }
    }
}

fn emit(app: &AppHandle, o: Outgoing) {
    let _ = match o {
        Outgoing::ThreadsChanged(v) => app.emit("threads-changed", json!({ "ids": dto::ids(&v) })),
        Outgoing::NewMail(v) => app.emit("new-mail", json!({ "ids": dto::ids(&v) })),
        Outgoing::SyncStatus(h) => app.emit("sync-status", dto::Health::from(h)),
        Outgoing::AuthRequired => app.emit("auth-required", json!({})),
        Outgoing::OpFailed {
            thrid,
            kind,
            subject,
        } => app.emit(
            "op-failed",
            json!({ "thrid": thrid.to_string(), "kind": kind, "subject": subject }),
        ),
        Outgoing::Sent { draft_id } => app.emit("sent", json!({ "draftId": draft_id.to_string() })),
        Outgoing::SendFailed { draft_id, reason } => app.emit(
            "send-failed",
            json!({ "draftId": draft_id.to_string(), "reason": reason }),
        ),
        Outgoing::SendRetrying { draft_id, reason } => app.emit(
            "send-retrying",
            json!({ "draftId": draft_id.to_string(), "reason": reason }),
        ),
        Outgoing::OutboxChanged => app.emit("outbox-changed", json!({})),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsmail_core::testing::FakeImap;
    use std::time::Duration;

    fn service(dir: &std::path::Path) -> MailService<FakeImap> {
        let fake = FakeImap::new();
        MailService::with_connector(dir, "u@example.com", move || {
            let c = fake.clone();
            async move { Ok::<_, CoreError>(c) }
        })
        .unwrap()
    }

    #[test]
    fn only_paths_of_the_last_drop_are_allowed() {
        let state = AppState::default();
        let (a, b) = (PathBuf::from("/tmp/a.pdf"), PathBuf::from("/tmp/b.pdf"));
        assert!(!state.all_dropped(std::slice::from_ref(&a)));
        state.set_dropped(vec![a.clone()]);
        assert!(state.all_dropped(std::slice::from_ref(&a)));
        assert!(!state.all_dropped(&[a.clone(), b.clone()]));
        state.set_dropped(vec![b]);
        assert!(!state.all_dropped(&[a]), "an older drop no longer counts");
    }

    #[tokio::test(start_paused = true)]
    async fn sync_starts_once_the_other_holder_quits() {
        let dir = tempfile::tempdir().unwrap();
        let other = service(dir.path()).start_sync().unwrap();
        let svc = Arc::new(service(dir.path()));
        let s = svc.clone();
        let task = tokio::spawn(async move { acquire_sync(&s, Duration::from_secs(60)).await });
        tokio::time::sleep(Duration::from_secs(61)).await;
        assert!(!task.is_finished());
        drop(other);
        tokio::time::sleep(Duration::from_secs(61)).await;
        assert!(task.await.unwrap().is_ok());
    }
}
