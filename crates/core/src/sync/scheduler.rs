//! Runs sync in the background: one IDLE connection that only listens,
//! one worker connection that syncs (2 of Gmail's allowed connections).
//!
//! The worker runs a pass on start, on every IDLE change, every
//! `shallow_every`, and at once on `wake_now`. Every pass looks for new
//! mail first. The initial header sync then advances one window per pass,
//! and bodies download in slices that stop at an IDLE change, so new mail
//! is never stuck behind a backlog. Once the initial sync is done, every
//! `deep_every` (and every wake) is a deep reconcile.
//! Queued user actions (the op queue) are sent first in every pass, and an
//! `ops_queued` notice starts a pass at once.
//! Errors back off from 1 s to 5 min; a revoked sign-in pauses everything
//! until `wake_now`.
//! A wake replaces both connections: after sleep they can be dead without
//! an error. A pass is never cut off for it, because a send or a draft
//! upload cut short and looked up in Gmail a second later may not be found
//! there yet, and would go out twice. The session's own timeout ends a pass
//! that hangs on a dead connection.
//!
//! What it logs is for a file the user may share: counts, ids, durations
//! and [`CoreError::class`], never the text of a mail or of an error.

use crate::blobs::BlobStore;
use crate::events::{CoreEvent, EventBus, SyncHealth, SyncProblem};
use crate::gmail::{Idle, IdleOutcome, ImapOps, SpecialUse};
use crate::ops;
use crate::outbox;
use crate::smtp::SmtpSender;
use crate::store::Store;
use crate::sync::bodies::{self, ByteBudget, DEFAULT_DAILY_BYTES};
use crate::sync::drafts;
use crate::sync::incremental::{self, ReconcileCursor, SyncReport};
use crate::sync::senders::{self, SenderCursor};
use crate::sync::{initial, unix_now};
use crate::{AccountId, CoreError, Result};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until};

/// `kv` key holding the Unix time of the last successful pass.
pub const LAST_SYNC_KEY: &str = "last_sync_ok";

/// How long a failed action stays in the queue table.
const FAILED_OP_KEEP_SECS: i64 = 30 * 24 * 3600;
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(300);
/// Extra passes after a send. A mail to oneself can show up in All Mail
/// before Gmail adds `\Inbox`, and IDLE need not report the label.
const AFTER_SEND: [Duration; 3] = [
    Duration::from_secs(3),
    Duration::from_secs(10),
    Duration::from_secs(30),
];
/// "Until woken": long enough to never fire.
const FOREVER: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

#[derive(Debug, Clone)]
pub struct SchedulerConfig {
    pub idle_reissue: Duration,
    pub shallow_every: Duration,
    pub deep_every: Duration,
    pub health_warn_after: Duration,
    pub initial_window: u32,
    pub daily_body_bytes: u64,
    /// Bodies downloaded between two checks for new mail.
    pub body_slice: u32,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        SchedulerConfig {
            idle_reissue: Duration::from_secs(9 * 60),
            shallow_every: Duration::from_secs(2 * 60),
            deep_every: Duration::from_secs(24 * 3600),
            health_warn_after: Duration::from_secs(5 * 60),
            initial_window: initial::DEFAULT_WINDOW,
            daily_body_bytes: DEFAULT_DAILY_BYTES,
            body_slice: 25,
        }
    }
}

pub struct SchedulerHandle {
    wake: watch::Sender<u64>,
    shutdown: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    lock: Option<crate::lock::SyncLock>,
}

/// Dropping the handle stops sync at once (tasks are aborted) and only then
/// releases the sync lock.
impl Drop for SchedulerHandle {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        for t in &self.tasks {
            t.abort();
        }
        self.tasks.clear();
        self.lock.take();
    }
}

impl SchedulerHandle {
    /// Sync now, over new connections: after a system wake, a network
    /// change or a new sign-in.
    pub fn wake_now(&self) {
        self.wake.send_modify(|n| *n += 1);
    }

    pub async fn shutdown(mut self) {
        let _ = self.shutdown.send(true);
        for t in std::mem::take(&mut self.tasks) {
            let _ = t.await;
        }
    }

    /// Like dropping the handle, but returns only when nothing runs any more.
    pub async fn stop(mut self) {
        let _ = self.shutdown.send(true);
        for t in std::mem::take(&mut self.tasks) {
            t.abort();
            let _ = t.await;
        }
    }

    /// Keeps `lock` until the handle is dropped.
    pub(crate) fn hold(mut self, lock: crate::lock::SyncLock) -> Self {
        self.lock = Some(lock);
        self
    }
}

/// How the worker sends queued mail.
pub struct Outbound {
    pub smtp: Arc<dyn SmtpSender>,
    /// The account address, the SMTP envelope sender.
    pub from: String,
    /// Notified when a draft was saved, so the worker looks at when its
    /// upload is due.
    pub draft_saved: Arc<Notify>,
}

pub struct Scheduler;

impl Scheduler {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn<S, C, Fut>(
        cfg: SchedulerConfig,
        acct: AccountId,
        connect: C,
        store: Store,
        blobs: BlobStore,
        bus: EventBus,
        ops_queued: Arc<Notify>,
        outbound: Outbound,
    ) -> SchedulerHandle
    where
        S: ImapOps + Idle + Send + 'static,
        C: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<S>> + Send + 'static,
    {
        let connect = Arc::new(connect);
        let (wake_tx, wake_rx) = watch::channel(0u64);
        let (stop_tx, stop_rx) = watch::channel(false);
        let changed = Arc::new(Notify::new());
        let dirty = Arc::new(AtomicBool::new(false));
        let now = Instant::now();
        let worker = Worker {
            budget: ByteBudget::daily(cfg.daily_body_bytes),
            cfg: cfg.clone(),
            acct,
            connect: connect.clone(),
            store,
            blobs,
            bus,
            outbound,
            changed: changed.clone(),
            dirty: dirty.clone(),
            wake: wake_rx.clone(),
            stop: stop_rx.clone(),
            started: now,
            last_success: None,
            connected: false,
            warned: false,
            problem: None,
            next_deep: now,
            deep: None,
            after_send: AFTER_SEND.len(),
            senders: Some(SenderCursor::default()),
            uploads_resumed: false,
        };
        // A queued action wakes the worker and cuts a body slice short,
        // like an IDLE change does.
        let forward = {
            let (changed, dirty) = (changed.clone(), dirty.clone());
            let mut stop = stop_rx.clone();
            async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.changed() => return,
                        _ = ops_queued.notified() => {}
                    }
                    dirty.store(true, Ordering::SeqCst);
                    changed.notify_one();
                }
            }
        };
        let idle = IdleLoop {
            cfg,
            connect,
            changed,
            dirty,
            wake: wake_rx,
            stop: stop_rx,
        };
        SchedulerHandle {
            wake: wake_tx,
            shutdown: stop_tx,
            tasks: vec![
                tokio::spawn(worker.run()),
                tokio::spawn(idle.run()),
                tokio::spawn(forward),
            ],
            lock: None,
        }
    }
}

enum Woke {
    Timer,
    Wake,
    Changed,
    Shutdown,
}

fn needs_sign_in(e: &CoreError) -> bool {
    SyncProblem::of(e) == SyncProblem::SignedOut
}

fn ms_since(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

fn next_backoff(b: &mut Duration) -> Duration {
    let d = *b;
    *b = (*b * 2).min(BACKOFF_MAX);
    d
}

struct Worker<C> {
    cfg: SchedulerConfig,
    acct: AccountId,
    connect: Arc<C>,
    store: Store,
    blobs: BlobStore,
    bus: EventBus,
    outbound: Outbound,
    changed: Arc<Notify>,
    /// Set by IDLE on a change; cuts a body slice short.
    dirty: Arc<AtomicBool>,
    wake: watch::Receiver<u64>,
    stop: watch::Receiver<bool>,
    started: Instant,
    /// When, as an `Instant` (for timers) and in Unix seconds (for the UI).
    last_success: Option<(Instant, i64)>,
    connected: bool,
    warned: bool,
    /// Why the last attempt failed, until a pass succeeds.
    problem: Option<SyncProblem>,
    next_deep: Instant,
    /// Where an unfinished deep reconcile goes on.
    deep: Option<ReconcileCursor>,
    /// Next entry of [`AFTER_SEND`]; past its end when no send was recent.
    after_send: usize,
    /// Where the sender backfill goes on; `None` when it is done.
    senders: Option<SenderCursor>,
    budget: ByteBudget,
    /// Uploads left over from the last run were made due.
    uploads_resumed: bool,
}

impl<C, Fut, S> Worker<C>
where
    S: ImapOps + Idle + Send + 'static,
    C: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S>> + Send + 'static,
{
    async fn run(mut self) {
        let mut backoff = BACKOFF_MIN;
        tracing::info!("sync started");
        loop {
            let started = Instant::now();
            let mut conn = match (self.connect)().await {
                Ok(c) => c,
                Err(e) => {
                    if !self.after_error(&e, &mut backoff).await {
                        return;
                    }
                    continue;
                }
            };
            // Actions left `running` by a crash or quit go out again;
            // failed ones are forgotten after 30 days.
            if let Err(e) = self.start_ops() {
                if !self.after_error(&e, &mut backoff).await {
                    return;
                }
                continue;
            }
            self.connected = true;
            tracing::info!(ms = ms_since(started), "connected");
            loop {
                let started = Instant::now();
                match self.pass(&mut conn).await {
                    Ok(more_bodies) => {
                        let ms = ms_since(started);
                        tracing::info!(ms, more = more_bodies, "sync pass done");
                        backoff = BACKOFF_MIN;
                        let now = unix_now();
                        self.last_success = Some((Instant::now(), now));
                        // For readers in other processes (`mailctl health`).
                        let _ = self.store.kv_set(LAST_SYNC_KEY, &now.to_string());
                        self.warned = false;
                        self.problem = None;
                        self.emit_status();
                        let pause = if more_bodies {
                            Duration::ZERO
                        } else {
                            let recheck = AFTER_SEND.get(self.after_send).copied();
                            self.after_send += usize::from(recheck.is_some());
                            self.cfg
                                .shallow_every
                                .min(self.until_next_send())
                                .min(recheck.unwrap_or(FOREVER))
                        };
                        match self.wait(pause, true).await {
                            Woke::Shutdown => return,
                            Woke::Wake => break, // reconnect
                            Woke::Timer | Woke::Changed => {}
                        }
                    }
                    Err(e) => {
                        // What the pass stored before it failed was not
                        // reported, and the next pass finds no difference.
                        self.bus.emit(CoreEvent::ThreadsChanged(Vec::new()));
                        if !self.after_error(&e, &mut backoff).await {
                            return;
                        }
                        break; // reconnect
                    }
                }
            }
        }
    }

    fn start_ops(&mut self) -> Result<()> {
        self.store.requeue_running(self.acct)?;
        // A send cut off mid-way is checked against Gmail before it goes
        // again.
        self.store.requeue_sending(self.acct)?;
        self.store
            .prune_failed(self.acct, unix_now() - FAILED_OP_KEEP_SECS)
    }

    /// One sync pass. Returns whether work (headers or bodies) is still
    /// waiting.
    async fn pass(&mut self, conn: &mut S) -> Result<bool> {
        // This pass sees every change made until now.
        self.dirty.store(false, Ordering::SeqCst);
        if !self.uploads_resumed {
            self.store.resume_uploads(self.acct, unix_now())?;
            self.uploads_resumed = true;
        }
        if drafts::recover(
            conn,
            &mut self.store,
            &self.blobs,
            self.acct,
            &self.outbound.from,
        )
        .await?
        {
            self.bus.emit(CoreEvent::DraftsChanged);
        }
        // Mail whose undo window ended goes before anything else.
        let mails = outbox::send_due(
            conn,
            self.outbound.smtp.as_ref(),
            &mut self.store,
            &self.blobs,
            self.acct,
            &self.outbound.from,
            &self.bus,
            unix_now(),
        )
        .await?;
        if mails > 0 {
            self.after_send = 0;
        }
        // A send still in its undo window stops the long steps below when
        // the window ends; one queued later sets `dirty` and stops them too.
        let send_at = self.store.next_send_at(self.acct)?;
        let stop = {
            let (dirty, wake) = (self.dirty.clone(), self.wake.clone());
            move || {
                dirty.load(Ordering::SeqCst)
                    || wake.has_changed().unwrap_or(false)
                    || send_at.is_some_and(|at| unix_now() >= at)
            }
        };
        // User actions first: the pass below must not look at stale server
        // state for messages the user already moved.
        let sent = ops::drain(conn, &mut self.store, self.acct, &self.bus, unix_now()).await?;
        if sent.done + sent.failed > 0 {
            tracing::info!(done = sent.done, failed = sent.failed, "actions sent");
        }
        if !sent.threads.is_empty() {
            self.bus.emit(CoreEvent::ThreadsChanged(sent.threads));
        }
        let synced = SpecialUse::SYNCED.map(SpecialUse::attr);
        let initial_done = self.store.initial_sync_done(self.acct, &synced)?;
        // New mail first: the rest of the shallow pass takes seconds more.
        let report = incremental::new_mail(conn, &mut self.store, self.acct).await?;
        self.publish(&report)?;
        let report = incremental::shallow(conn, &mut self.store, self.acct).await?;
        self.publish(&report)?;
        self.store.remove_unused_blobs(&self.blobs)?;
        let mut more_drafts = false;
        if initial_done {
            more_drafts = self.sync_drafts(conn).await?;
        }
        if initial_done && (self.deep.is_some() || Instant::now() >= self.next_deep) {
            // After the new mail is out: on a large mailbox this takes a
            // minute or more, so a queued action or an IDLE change stops it
            // between steps; the next pass sends the action and goes on.
            let cur = self.deep.get_or_insert_with(ReconcileCursor::default);
            let (report, done) =
                incremental::reconcile_until(conn, &mut self.store, self.acct, cur, &stop).await?;
            self.publish(&report)?;
            if !done {
                return Ok(true);
            }
            self.deep = None;
            // Messages the backfill had to pass over get another try.
            self.senders = Some(SenderCursor::default());
            self.next_deep = Instant::now() + self.cfg.deep_every;
        }
        if !initial_done {
            if initial::step(conn, &mut self.store, self.acct, self.cfg.initial_window).await? {
                // Headers were just fetched in full: only categories are
                // missing, a deep reconcile can wait its turn.
                initial::backfill_from_search(conn, &mut self.store, self.acct).await?;
                self.next_deep = Instant::now() + self.cfg.deep_every;
            }
            return Ok(true);
        }
        if let Some(cur) = &mut self.senders {
            let (threads, done) =
                senders::step(conn, &mut self.store, &self.blobs, self.acct, cur).await?;
            if done {
                self.senders = None;
            }
            if !threads.is_empty() {
                self.bus.emit(CoreEvent::ThreadsChanged(threads));
            }
        }
        let stored = bodies::run_slice(
            conn,
            &mut self.store,
            &self.blobs,
            self.acct,
            &mut self.budget,
            self.cfg.body_slice,
            &stop,
        )
        .await?;
        if !stored.is_empty() {
            tracing::info!(count = stored.len(), "bodies stored");
            // The rows got their snippet and attachment mark.
            let threads = self.store.thread_ids(self.acct, &stored)?;
            self.bus.emit(CoreEvent::ThreadsChanged(threads));
        }
        Ok(stored.len() >= self.cfg.body_slice as usize
            || self.senders.is_some()
            || more_drafts
            || stop())
    }

    /// Changes made in Gmail first, so an upload does not replace a version
    /// nobody has seen here. Returns whether more drafts wait to be read.
    async fn sync_drafts(&mut self, conn: &mut S) -> Result<bool> {
        let (store, blobs, acct) = (&mut self.store, &self.blobs, self.acct);
        let me = &self.outbound.from;
        let pulled = drafts::pull(conn, store, blobs, acct, me, unix_now()).await?;
        if pulled.changed {
            self.bus.emit(CoreEvent::DraftsChanged);
        }
        if drafts::push(conn, store, blobs, acct, me, unix_now()).await? {
            self.bus.emit(CoreEvent::DraftsChanged);
        }
        drafts::empty_trash_list(conn, store, acct, unix_now()).await?;
        Ok(pulled.more)
    }

    fn publish(&self, report: &SyncReport) -> Result<()> {
        if !report.threads.is_empty() {
            self.bus
                .emit(CoreEvent::ThreadsChanged(report.threads.clone()));
        }
        let inbox = self.store.with_label(self.acct, &report.new, "\\Inbox")?;
        if !report.is_empty() {
            tracing::info!(
                new = report.new.len(),
                new_in_inbox = inbox.len(),
                changed = report.changed.len(),
                removed = report.removed.len(),
                "changes from Gmail"
            );
        }
        if !inbox.is_empty() {
            self.bus.emit(CoreEvent::NewMail(inbox));
        }
        Ok(())
    }

    /// Reports the error and waits before the next try. `false` means
    /// shut down.
    async fn after_error(&mut self, e: &CoreError, backoff: &mut Duration) -> bool {
        self.connected = false;
        self.problem = Some(SyncProblem::of(e));
        tracing::warn!(class = e.class(), "sync failed");
        // No pass reaches the outbox now: say so for mail already due, or
        // it waits unseen (it is in neither Drafts nor Sent).
        for row in self
            .store
            .due_sends(self.acct, unix_now())
            .unwrap_or_default()
        {
            self.bus.emit(CoreEvent::SendRetrying {
                draft_id: row.draft_id.0,
                reason: e.to_string(),
            });
        }
        if needs_sign_in(e) {
            self.bus.emit(CoreEvent::AuthRequired);
            self.emit_status();
            loop {
                match self.wait(FOREVER, false).await {
                    Woke::Shutdown => return false,
                    Woke::Wake => return true,
                    Woke::Timer | Woke::Changed => {}
                }
            }
        }
        self.emit_status();
        match self.wait(next_backoff(backoff), false).await {
            Woke::Shutdown => return false,
            // The network may need a few seconds after a system wake.
            Woke::Wake => *backoff = BACKOFF_MIN,
            Woke::Timer | Woke::Changed => {}
        }
        true
    }

    /// Waits `dur`, or less if woken. Emits the health warning when its
    /// time comes during the wait.
    async fn wait(&mut self, dur: Duration, listen_changed: bool) -> Woke {
        let until = Instant::now() + dur;
        loop {
            // Every save moves the upload of its draft, so look again.
            let upload_at = match listen_changed {
                true => Instant::now() + self.until_next_draft_sync(),
                false => until,
            };
            let warn_at = (!self.warned).then(|| self.since() + self.cfg.health_warn_after);
            let woke = tokio::select! {
                biased;
                _ = self.stop.changed() => Some(Woke::Shutdown),
                _ = self.wake.changed() => Some(Woke::Wake),
                _ = self.changed.notified(), if listen_changed => Some(Woke::Changed),
                _ = sleep_until(warn_at.unwrap_or(until)), if warn_at.is_some_and(|w| w < until) => None,
                _ = sleep_until(until.min(upload_at)) => Some(Woke::Timer),
                _ = self.outbound.draft_saved.notified(), if listen_changed => continue,
            };
            match woke {
                Some(w) => {
                    if matches!(w, Woke::Wake) {
                        tracing::info!("woken: sync over new connections");
                        self.next_deep = Instant::now();
                    }
                    return w;
                }
                None => {
                    self.warned = true;
                    let min = self.since().elapsed().as_secs() / 60;
                    tracing::warn!(min, "no successful sync for a while");
                    self.emit_status();
                }
            }
        }
    }

    /// Time until the next queued send is due; at least 1 s, so a row the
    /// clock has not reached yet cannot spin the loop.
    fn until_next_send(&self) -> Duration {
        match self.store.next_send_at(self.acct) {
            Ok(Some(at)) => Duration::from_secs((at - unix_now()).max(1) as u64),
            _ => FOREVER,
        }
    }

    /// Time until the next draft upload or removal is due; at least 1 s.
    fn until_next_draft_sync(&self) -> Duration {
        match self.store.next_draft_sync_at(self.acct) {
            Ok(Some(at)) => Duration::from_secs((at - unix_now()).max(1) as u64),
            _ => FOREVER,
        }
    }

    /// Start of the current stretch without a successful pass.
    fn since(&self) -> Instant {
        self.last_success.map_or(self.started, |(i, _)| i)
    }

    fn emit_status(&self) {
        let quiet = Instant::now().saturating_duration_since(self.since());
        let warning = (quiet >= self.cfg.health_warn_after)
            .then(|| format!("No successful sync for {} min", quiet.as_secs() / 60));
        let (pending_ops, failed_ops) = self.store.op_counts(self.acct).unwrap_or((0, 0));
        self.bus.emit(CoreEvent::SyncStatus(SyncHealth {
            last_success_at: self.last_success.map(|(_, t)| t),
            connected: self.connected,
            warning,
            pending_bodies: self.store.pending_bodies(self.acct).unwrap_or(0),
            pending_ops,
            failed_ops,
            problem: self.problem.clone(),
        }));
    }
}

/// Keeps an IDLE on All Mail and tells the worker when something changed.
struct IdleLoop<C> {
    cfg: SchedulerConfig,
    connect: Arc<C>,
    changed: Arc<Notify>,
    dirty: Arc<AtomicBool>,
    wake: watch::Receiver<u64>,
    stop: watch::Receiver<bool>,
}

impl<C, Fut, S> IdleLoop<C>
where
    S: ImapOps + Idle + Send + 'static,
    C: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<S>> + Send + 'static,
{
    async fn run(mut self) {
        let mut backoff = BACKOFF_MIN;
        'conn: loop {
            let mut conn = match (self.connect)().await {
                Ok(c) => c,
                Err(e) => {
                    if !self.pause(&e, &mut backoff).await {
                        return;
                    }
                    continue;
                }
            };
            if let Err(e) = conn.select(SpecialUse::All).await {
                if !self.pause(&e, &mut backoff).await {
                    return;
                }
                continue;
            }
            loop {
                let r = tokio::select! {
                    biased;
                    _ = self.stop.changed() => return,
                    _ = self.wake.changed() => {
                        backoff = BACKOFF_MIN;
                        continue 'conn;
                    }
                    r = conn.idle_wait(self.cfg.idle_reissue) => r,
                };
                match r {
                    Ok(IdleOutcome::Changed) => {
                        backoff = BACKOFF_MIN;
                        self.dirty.store(true, Ordering::SeqCst);
                        self.changed.notify_one();
                    }
                    Ok(IdleOutcome::Timeout) => backoff = BACKOFF_MIN,
                    Err(e) => {
                        if !self.pause(&e, &mut backoff).await {
                            return;
                        }
                        continue 'conn;
                    }
                }
            }
        }
    }

    /// `false` means shut down. The worker reports errors to the window.
    async fn pause(&mut self, e: &CoreError, backoff: &mut Duration) -> bool {
        tracing::warn!(class = e.class(), "IDLE connection failed");
        let d = if needs_sign_in(e) {
            FOREVER
        } else {
            next_backoff(backoff)
        };
        tokio::select! {
            biased;
            _ = self.stop.changed() => false,
            _ = self.wake.changed() => {
                *backoff = BACKOFF_MIN;
                true
            }
            _ = sleep(d) => true,
        }
    }
}
