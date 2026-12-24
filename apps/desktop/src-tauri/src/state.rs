//! The one `MailService` of the app and its sync task.

use crate::dto;
use crate::events::{Outgoing, forward};
use crate::notify::{self, Target};
use crate::settings::SettingsFile;
use roligmail_core::CoreError;
use roligmail_core::events::{SyncHealth, SyncProblem};
use roligmail_core::gmail::{GmailSession, Idle, ImapOps};
use roligmail_core::service::MailService;
use roligmail_core::sync::scheduler::SchedulerHandle;
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

/// How often a busy sync lock is tried again.
const SYNC_RETRY: Duration = Duration::from_secs(60);

/// How many sync events the Diagnostics screen can show.
const HISTORY: usize = 100;

pub type Service = MailService<GmailSession>;

/// One `SyncStatus`, and when it came (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncEvent {
    pub at: i64,
    pub health: SyncHealth,
}

#[derive(Default)]
pub struct AppState {
    svc: RwLock<Option<Arc<Service>>>,
    sync: Mutex<Option<SchedulerHandle>>,
    /// The event may fire before the window listens; `health` reports it too.
    busy: AtomicBool,
    /// Why sync fails now, from the last `SyncStatus`. With no sign-in sync
    /// fails once, before the window listens, so `health` reports it too.
    problem: Mutex<Option<SyncProblem>>,
    /// The last [`HISTORY`] sync events, newest first. In memory only: the
    /// texts of errors do not go to the disk with it.
    history: Mutex<VecDeque<SyncEvent>>,
    /// The files of the last drop on the window.
    dropped: Mutex<Vec<PathBuf>>,
    /// The thread the window shows, focused or not.
    open_thread: Mutex<Option<u64>>,
    /// What a clicked notification opens, until the window asks for it: the
    /// click may have launched the app.
    target: Mutex<Option<Target>>,
}

impl AppState {
    pub fn service(&self) -> Option<Arc<Service>> {
        self.svc.read().unwrap().clone()
    }

    pub fn sync_busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn sync_problem(&self) -> Option<SyncProblem> {
        self.problem.lock().unwrap().clone()
    }

    /// The last sync events, newest first.
    pub fn sync_history(&self) -> Vec<SyncEvent> {
        self.history.lock().unwrap().iter().cloned().collect()
    }

    pub fn open_thread(&self) -> Option<u64> {
        *self.open_thread.lock().unwrap()
    }

    pub fn set_open_thread(&self, thrid: Option<u64>) {
        *self.open_thread.lock().unwrap() = thrid;
    }

    pub fn set_target(&self, target: Target) {
        *self.target.lock().unwrap() = Some(target);
    }

    pub fn take_target(&self) -> Option<Target> {
        self.target.lock().unwrap().take()
    }

    /// Syncs now, over new connections: the old ones do not survive a sleep.
    /// `false`: no sync runs in this process.
    pub fn wake(&self) -> bool {
        let sync = self.sync.lock().unwrap();
        if let Some(sync) = &*sync {
            sync.wake_now();
        }
        sync.is_some()
    }

    /// Sync could not start, so no event will say why.
    fn not_started(&self, e: &CoreError) {
        tracing::error!(class = e.class(), "sync did not start");
        *self.problem.lock().unwrap() = Some(SyncProblem::of(e));
        self.busy.store(false, Ordering::Relaxed);
    }

    /// Keeps what a window that starts to listen later must still learn.
    fn remember(&self, o: &Outgoing) {
        if let Outgoing::SyncStatus(h) = o {
            *self.problem.lock().unwrap() = h.problem.clone();
            let at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let mut history = self.history.lock().unwrap();
            history.truncate(HISTORY - 1);
            history.push_front(SyncEvent {
                at,
                health: h.clone(),
            });
        }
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
        svc.always_show_images(app.state::<SettingsFile>().get().always_show_images);
        let svc = Arc::new(svc);
        let rx = svc.subscribe();
        let window = app.clone();
        // A new sign-in replaces the old sync, which still holds the lock.
        drop(self.sync.lock().unwrap().take());
        *self.problem.lock().unwrap() = None;
        tauri::async_runtime::spawn(forward(rx, move |o| {
            window.state::<AppState>().remember(&o);
            notify::follow(&window, &o);
            emit(&window, o)
        }));
        match svc.start_sync() {
            Ok(h) => *self.sync.lock().unwrap() = Some(h),
            Err(CoreError::SyncBusy) => {
                // Another process (e.g. `mailctl sync`) syncs now; take
                // over once it quits.
                self.busy.store(true, Ordering::Relaxed);
                tracing::warn!("another process syncs: waiting for it");
                let _ = app.emit("sync-busy", json!({ "busy": true }));
                let (app, svc) = (app.clone(), svc.clone());
                tauri::async_runtime::spawn(async move {
                    let st = app.state::<AppState>();
                    match acquire_sync(&svc, SYNC_RETRY).await {
                        Ok(h) => {
                            *st.sync.lock().unwrap() = Some(h);
                            st.busy.store(false, Ordering::Relaxed);
                        }
                        Err(e) => st.not_started(&e),
                    }
                    let _ = app.emit("sync-busy", json!({ "busy": false }));
                });
            }
            Err(e) => self.not_started(&e),
        }
        *self.svc.write().unwrap() = Some(svc);
        notify::ask(app);
    }
}

/// Starts sync, trying again every `every` while another process holds
/// the sync lock.
pub async fn acquire_sync<S>(
    svc: &MailService<S>,
    every: Duration,
) -> roligmail_core::Result<SchedulerHandle>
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
        Outgoing::DraftsChanged => app.emit("drafts-changed", json!({})),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use roligmail_core::AuthError;
    use roligmail_core::testing::FakeImap;
    use std::time::Duration;

    fn service(dir: &std::path::Path) -> MailService<FakeImap> {
        let fake = FakeImap::new();
        MailService::with_connector(dir, "u@example.com", move || {
            let c = fake.clone();
            async move { Ok::<_, CoreError>(c) }
        })
        .unwrap()
    }

    /// With no sign-in, sync reports once and then waits. That is before
    /// the window listens, so the state must keep it.
    #[tokio::test]
    async fn signed_out_before_the_window_listens_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let svc = MailService::<FakeImap>::with_connector(dir.path(), "u@example.com", || async {
            Err(CoreError::Auth(AuthError::InvalidGrant))
        })
        .unwrap();
        let state = Arc::new(AppState::default());
        assert_eq!(state.sync_problem(), None);
        let (rx, st) = (svc.subscribe(), state.clone());
        let (told, mut wait) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(forward(rx, move |o| {
            st.remember(&o);
            let _ = told.send(());
        }));
        let _sync = svc.start_sync().unwrap();
        wait.recv().await.unwrap();
        assert_eq!(state.sync_problem(), Some(SyncProblem::SignedOut));
    }

    #[test]
    fn history_keeps_the_last_100_sync_events_newest_first() {
        let state = AppState::default();
        for pending_bodies in 0..150 {
            state.remember(&Outgoing::SyncStatus(SyncHealth {
                last_success_at: None,
                connected: true,
                warning: None,
                pending_bodies,
                pending_ops: 0,
                failed_ops: 0,
                problem: None,
            }));
            state.remember(&Outgoing::OutboxChanged);
        }
        let kept: Vec<u32> = state
            .sync_history()
            .iter()
            .map(|e| e.health.pending_bodies)
            .collect();
        assert_eq!(kept, (50..150).rev().collect::<Vec<_>>());
        assert!(state.sync_history()[0].at > 0);
    }

    #[test]
    fn a_sync_that_did_not_start_says_why() {
        let state = AppState::default();
        state.busy.store(true, Ordering::Relaxed);
        state.not_started(&CoreError::Imap("disk".into()));
        assert!(!state.sync_busy());
        let why = SyncProblem::Failed("imap error: disk".into());
        assert_eq!(state.sync_problem(), Some(why));
    }

    #[test]
    fn waking_without_a_sync_says_so() {
        assert!(!AppState::default().wake());
    }

    #[test]
    fn a_clicked_target_is_handed_out_once() {
        let state = AppState::default();
        assert_eq!(state.take_target(), None);
        state.set_target(Target::Primary);
        state.set_target(Target::Thread(7));
        assert_eq!(state.take_target(), Some(Target::Thread(7)));
        assert_eq!(state.take_target(), None);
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
