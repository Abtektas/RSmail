//! The accounts of the app: for each its `MailService` and its sync task.

use crate::dto::{self, MailId};
use crate::events::{Outgoing, forward};
use crate::notify::{self, Target};
use crate::settings::SettingsFile;
use roligmail_core::CoreError;
use roligmail_core::accounts::{self, AccountNo, InAccount};
use roligmail_core::auth::SecretStore;
use roligmail_core::events::{SyncHealth, SyncProblem};
use roligmail_core::gmail::{Idle, ImapOps};
use roligmail_core::service::MailService;
use roligmail_core::smime::card::Card;
use roligmail_core::sync::scheduler::SchedulerHandle;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::async_runtime::{JoinHandle, spawn_blocking};
use tauri::{AppHandle, Emitter, Manager};

/// How often a busy sync lock is tried again.
const SYNC_RETRY: Duration = Duration::from_secs(60);

/// Longest wait for commands that still use a mailbox that is being closed.
/// The slowest, a download, gives up sooner.
const CLOSING: Duration = Duration::from_secs(45);

/// How many sync events the Diagnostics screen can show.
const HISTORY: usize = 100;

pub type Service = MailService<roligmail_core::session::Session>;

/// One `SyncStatus`, and when it came (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncEvent {
    pub at: i64,
    pub health: SyncHealth,
}

/// How the sync of one account goes. It outlives a new sign-in.
#[derive(Default)]
pub struct Sync {
    handle: Mutex<Option<SchedulerHandle>>,
    /// Waits for another process that syncs, to take over.
    waiting: Mutex<Option<JoinHandle<()>>>,
    /// The event may fire before the window listens; `health` reports it too.
    busy: AtomicBool,
    /// Why sync fails now, from the last `SyncStatus`. With no sign-in sync
    /// fails once, before the window listens, so `health` reports it too.
    problem: Mutex<Option<SyncProblem>>,
    /// The last [`HISTORY`] sync events, newest first. In memory only: the
    /// texts of errors do not go to the disk with it.
    history: Mutex<VecDeque<SyncEvent>>,
}

impl Sync {
    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    pub fn problem(&self) -> Option<SyncProblem> {
        self.problem.lock().unwrap().clone()
    }

    /// The last sync events, newest first.
    pub fn history(&self) -> Vec<SyncEvent> {
        self.history.lock().unwrap().iter().cloned().collect()
    }

    /// Syncs now, over new connections: the old ones do not survive a sleep.
    /// `false`: no sync runs in this process.
    pub fn wake(&self) -> bool {
        let handle = self.handle.lock().unwrap();
        if let Some(handle) = &*handle {
            handle.wake_now();
        }
        handle.is_some()
    }

    /// Ends sync and the wait for it. Nothing of it runs any more after this.
    async fn stop(&self) {
        // First the wait: it could start a sync.
        let waiting = self.waiting.lock().unwrap().take();
        if let Some(waiting) = waiting {
            waiting.abort();
            let _ = waiting.await;
        }
        let handle = self.handle.lock().unwrap().take();
        if let Some(handle) = handle {
            handle.stop().await;
        }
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
}

#[derive(Default)]
struct Account {
    /// `None` while its sync starts.
    svc: Option<Arc<Service>>,
    sync: Arc<Sync>,
}

#[derive(Default)]
pub struct AppState {
    /// The folder of the first account, with those of the others in it.
    data_dir: PathBuf,
    accounts: RwLock<BTreeMap<AccountNo, Account>>,
    /// The smart card of the user, for all accounts.
    card: Arc<Card>,
    /// The files of the last drop on the window.
    dropped: Mutex<Vec<PathBuf>>,
    /// The thread the window shows, focused or not.
    open_thread: Mutex<Option<MailId>>,
    /// What a clicked notification opens, until the window asks for it: the
    /// click may have launched the app.
    target: Mutex<Option<Target>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf) -> Self {
        AppState {
            data_dir,
            ..AppState::default()
        }
    }

    pub fn card(&self) -> Arc<Card> {
        self.card.clone()
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The accounts that are open or being opened.
    pub fn numbers(&self) -> Vec<AccountNo> {
        self.accounts.read().unwrap().keys().copied().collect()
    }

    /// `None`: the account is not signed in. It never stands in for another.
    pub fn service(&self, account: AccountNo) -> Option<Arc<Service>> {
        self.accounts.read().unwrap().get(&account)?.svc.clone()
    }

    /// Of every account that is signed in, in order.
    pub fn services(&self) -> Vec<Arc<Service>> {
        let accounts = self.accounts.read().unwrap();
        accounts.values().filter_map(|a| a.svc.clone()).collect()
    }

    pub fn sync(&self, account: AccountNo) -> Arc<Sync> {
        let mut accounts = self.accounts.write().unwrap();
        accounts.entry(account).or_default().sync.clone()
    }

    /// Makes `svc` the mailbox of its account; an older one goes.
    pub fn install(&self, svc: Arc<Service>) {
        let account = svc.number();
        let mut accounts = self.accounts.write().unwrap();
        accounts.entry(account).or_default().svc = Some(svc);
    }

    /// Ends the sync of `account` and lets go of its mailbox, then waits for
    /// the commands that still use it.
    async fn close(&self, account: AccountNo) {
        let Some(Account { svc, sync }) = self.accounts.write().unwrap().remove(&account) else {
            return;
        };
        sync.stop().await;
        let Some(svc) = svc else { return };
        let unused = async {
            while Arc::strong_count(&svc) > 1 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        if tokio::time::timeout(CLOSING, unused).await.is_err() {
            tracing::warn!(%account, "a closed mailbox is still in use");
        }
    }

    /// Closes `account` and deletes it from this Mac. After an error it is
    /// closed all the same.
    pub async fn remove(
        &self,
        account: AccountNo,
        secrets: Arc<dyn SecretStore>,
    ) -> roligmail_core::Result<()> {
        self.close(account).await;
        let dir = self.data_dir.clone();
        spawn_blocking(move || accounts::remove(&dir, account, secrets.as_ref()))
            .await
            .map_err(|e| CoreError::Io(std::io::Error::other(e)))?
    }

    pub fn open_thread(&self) -> Option<MailId> {
        *self.open_thread.lock().unwrap()
    }

    pub fn set_open_thread(&self, thrid: Option<MailId>) {
        *self.open_thread.lock().unwrap() = thrid;
    }

    pub fn set_target(&self, target: Target) {
        *self.target.lock().unwrap() = Some(target);
    }

    pub fn take_target(&self) -> Option<Target> {
        self.target.lock().unwrap().take()
    }

    /// [`Sync::wake`] for every account.
    pub fn wake(&self) {
        for account in self.accounts.read().unwrap().values() {
            account.sync.wake();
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

    /// Installs a signed-in service, forwards its events and starts sync.
    pub fn start(&self, app: &AppHandle, svc: Service) {
        // Sync spawns tokio tasks; setup() runs outside the runtime.
        let _rt = tauri::async_runtime::handle().inner().enter();
        svc.always_show_images(app.state::<SettingsFile>().get().always_show_images);
        let account = svc.number();
        let sync = self.sync(account);
        let svc = Arc::new(svc);
        let rx = svc.subscribe();
        // A new sign-in replaces the old sync, which still holds the lock.
        if let Some(waiting) = sync.waiting.lock().unwrap().take() {
            waiting.abort();
        }
        drop(sync.handle.lock().unwrap().take());
        *sync.problem.lock().unwrap() = None;
        let (window, status) = (app.clone(), sync.clone());
        tauri::async_runtime::spawn(forward(rx, move |o| {
            status.remember(&o);
            notify::follow(&window, account, &o);
            emit(&window, account, o)
        }));
        match svc.start_sync() {
            Ok(h) => *sync.handle.lock().unwrap() = Some(h),
            Err(CoreError::SyncBusy) => {
                // Another process (e.g. `mailctl sync`) syncs now; take
                // over once it quits.
                sync.busy.store(true, Ordering::Relaxed);
                tracing::warn!("another process syncs: waiting for it");
                let busy = move |busy| json!({ "account": account, "busy": busy });
                let _ = app.emit("sync-busy", busy(true));
                let (app, svc, waits) = (app.clone(), svc.clone(), sync.clone());
                let waiting = tauri::async_runtime::spawn(async move {
                    match acquire_sync(&svc, SYNC_RETRY).await {
                        Ok(h) => {
                            *waits.handle.lock().unwrap() = Some(h);
                            waits.busy.store(false, Ordering::Relaxed);
                        }
                        Err(e) => waits.not_started(&e),
                    }
                    let _ = app.emit("sync-busy", busy(false));
                });
                *sync.waiting.lock().unwrap() = Some(waiting);
            }
            Err(e) => sync.not_started(&e),
        }
        self.install(svc);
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

/// Tells the window. What names an account or an id of it says which.
fn emit(app: &AppHandle, account: AccountNo, o: Outgoing) {
    let ids = |v: &[u64]| json!({ "account": account, "ids": dto::ids(account, v) });
    let draft = |id: i64| InAccount::new(account, id);
    let _ = match o {
        Outgoing::ThreadsChanged(v) => app.emit("threads-changed", ids(&v)),
        Outgoing::NewMail(v) => app.emit("new-mail", ids(&v)),
        Outgoing::SyncStatus(h) => app.emit(
            "sync-status",
            dto::SyncStatus {
                account,
                health: h.into(),
            },
        ),
        Outgoing::OpFailed {
            thrid,
            kind,
            subject,
        } => app.emit(
            "op-failed",
            json!({ "thrid": InAccount::new(account, thrid), "kind": kind, "subject": subject }),
        ),
        Outgoing::Sent { draft_id } => app.emit("sent", json!({ "draftId": draft(draft_id) })),
        Outgoing::SendFailed { draft_id, reason } => app.emit(
            "send-failed",
            json!({ "draftId": draft(draft_id), "reason": reason }),
        ),
        Outgoing::SendRetrying { draft_id, reason } => app.emit(
            "send-retrying",
            json!({ "draftId": draft(draft_id), "reason": reason }),
        ),
        Outgoing::OutboxChanged => app.emit("outbox-changed", json!({ "account": account })),
        Outgoing::DraftsChanged => app.emit("drafts-changed", json!({ "account": account })),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use roligmail_core::AuthError;
    use roligmail_core::testing::FakeImap;
    use std::time::Duration;

    fn mail(id: u64) -> MailId {
        InAccount::new(AccountNo::FIRST, id)
    }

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
        let state = Arc::new(Sync::default());
        assert_eq!(state.problem(), None);
        let (rx, st) = (svc.subscribe(), state.clone());
        let (told, mut wait) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(forward(rx, move |o| {
            st.remember(&o);
            let _ = told.send(());
        }));
        let _sync = svc.start_sync().unwrap();
        wait.recv().await.unwrap();
        assert_eq!(state.problem(), Some(SyncProblem::SignedOut));
    }

    #[test]
    fn history_keeps_the_last_100_sync_events_newest_first() {
        let state = Sync::default();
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
            .history()
            .iter()
            .map(|e| e.health.pending_bodies)
            .collect();
        assert_eq!(kept, (50..150).rev().collect::<Vec<_>>());
        assert!(state.history()[0].at > 0);
    }

    #[test]
    fn a_sync_that_did_not_start_says_why() {
        let state = Sync::default();
        state.busy.store(true, Ordering::Relaxed);
        state.not_started(&CoreError::Imap("disk".into()));
        assert!(!state.busy());
        let why = SyncProblem::Failed("imap error: disk".into());
        assert_eq!(state.problem(), Some(why));
    }

    #[test]
    fn waking_without_a_sync_says_so() {
        assert!(!Sync::default().wake());
    }

    #[test]
    fn a_clicked_target_is_handed_out_once() {
        let state = AppState::default();
        assert_eq!(state.take_target(), None);
        state.set_target(Target::Primary(AccountNo::FIRST));
        state.set_target(Target::Thread(mail(7)));
        assert_eq!(state.take_target(), Some(Target::Thread(mail(7))));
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
