mod common;

use common::{fixture, meta};
use roligmail_core::blobs::BlobStore;
use roligmail_core::events::{CoreEvent, EventBus, SyncProblem};
use roligmail_core::gmail::SpecialUse;
use roligmail_core::store::{Action, Category, Flags, Scope, Store, View};
use roligmail_core::sync::scheduler::Outbound;
use roligmail_core::sync::scheduler::{Scheduler, SchedulerConfig, SchedulerHandle};
use roligmail_core::testing::{FakeImap, FakeSmtp};
use roligmail_core::{AuthError, CoreError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::broadcast::Receiver;

const MIN: Duration = Duration::from_secs(60);

struct Run {
    fake: FakeImap,
    handle: SchedulerHandle,
    rx: Receiver<CoreEvent>,
    connects: Arc<AtomicUsize>,
    /// Set to let connects succeed that `fail` made fail.
    healed: Arc<AtomicBool>,
    ops_queued: Arc<Notify>,
    db: std::path::PathBuf,
    smtp: FakeSmtp,
    draft_saved: Arc<Notify>,
    _dir: tempfile::TempDir,
}

fn mailbox(n: u64) -> FakeImap {
    let mut fake = FakeImap::new();
    for i in 1..=n {
        fake.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
    }
    fake
}

fn start(fake: FakeImap, fail: Option<fn() -> CoreError>) -> Run {
    let f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let bus = EventBus::new();
    let rx = bus.subscribe();
    let connects = Arc::new(AtomicUsize::new(0));
    let healed = Arc::new(AtomicBool::new(false));
    let (c, h, shared) = (connects.clone(), healed.clone(), fake.clone());
    let connect = move || {
        c.fetch_add(1, Ordering::SeqCst);
        let conn = shared.clone();
        let fail = fail.filter(|_| !h.load(Ordering::SeqCst));
        async move {
            match fail {
                Some(e) => Err(e()),
                None => Ok::<_, CoreError>(conn),
            }
        }
    };
    let ops_queued = Arc::new(Notify::new());
    let draft_saved = Arc::new(Notify::new());
    let db = f.dir.path().join("mail.db");
    let smtp = FakeSmtp::new();
    let handle = Scheduler::spawn(
        SchedulerConfig::default(),
        f.acct,
        connect,
        f.store,
        blobs,
        bus,
        ops_queued.clone(),
        Outbound {
            smtp: Arc::new(smtp.clone()),
            from: "user@example.com".into(),
            draft_saved: draft_saved.clone(),
        },
    );
    Run {
        fake,
        handle,
        rx,
        connects,
        healed,
        ops_queued,
        db,
        smtp,
        draft_saved,
        _dir: f.dir,
    }
}

fn drain(rx: &mut Receiver<CoreEvent>) -> Vec<CoreEvent> {
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(e);
    }
    out
}

/// The `problem` of every status, oldest first.
fn problems(events: &[CoreEvent]) -> Vec<Option<SyncProblem>> {
    events
        .iter()
        .filter_map(|e| match e {
            CoreEvent::SyncStatus(h) => Some(h.problem.clone()),
            _ => None,
        })
        .collect()
}

fn new_mail(events: &[CoreEvent]) -> Vec<u64> {
    events
        .iter()
        .filter_map(|e| match e {
            CoreEvent::NewMail(ids) => Some(ids.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[tokio::test(start_paused = true)]
async fn idle_reissued_every_9_min() {
    let r = start(mailbox(3), None);
    tokio::time::sleep(30 * MIN).await;
    let calls = r.fake.idle_calls();
    assert!(calls.len() >= 4, "{calls:?}");
    assert!(calls.iter().all(|d| *d == 9 * MIN));
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn shallow_runs_on_idle_change_and_every_2_min() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    drain(&mut r.rx);
    r.fake.add(meta(4, 4, 4, Flags::empty(), &["\\Inbox"]));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        new_mail(&drain(&mut r.rx)),
        vec![4],
        "IDLE change triggers a pass at once"
    );

    r.fake.clear_calls();
    tokio::time::sleep(7 * MIN).await;
    let all_selects = r
        .fake
        .select_calls()
        .iter()
        .filter(|f| **f == SpecialUse::All)
        .count();
    assert!(
        all_selects >= 3,
        "periodic shallow every 2 min: {all_selects}"
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn health_warning_after_5_min_of_failures() {
    let mut r = start(
        FakeImap::new(),
        Some(|| CoreError::Io(std::io::ErrorKind::ConnectionRefused.into())),
    );
    tokio::time::sleep(4 * MIN).await;
    let early = drain(&mut r.rx);
    assert!(
        early
            .iter()
            .any(|e| matches!(e, CoreEvent::SyncStatus(h) if !h.connected))
    );
    assert!(
        early
            .iter()
            .all(|e| !matches!(e, CoreEvent::SyncStatus(h) if h.warning.is_some()))
    );
    tokio::time::sleep(2 * MIN).await;
    let late = drain(&mut r.rx);
    assert!(
        late.iter()
            .any(|e| matches!(e, CoreEvent::SyncStatus(h) if h.warning.is_some()))
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn categories_after_initial_sync_deep_daily() {
    let r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    // The initial sync ends with the search backfill: 5 category searches
    // and `has:attachment`.
    assert_eq!(r.fake.search_raw_calls(), 6);
    assert!(
        r.fake
            .fetch_changed_calls()
            .iter()
            .all(|(_, since, _)| *since > 0),
        "no full flag scan right after the initial sync"
    );
    tokio::time::sleep(12 * 60 * MIN).await;
    assert_eq!(r.fake.search_raw_calls(), 6);
    tokio::time::sleep(12 * 60 * MIN).await;
    // A deep pass ends with the category backfill too.
    assert_eq!(r.fake.search_raw_calls(), 12);
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_not_stuck_behind_initial_sync() {
    // 6 windows of 500 headers, 1 s each.
    let mut fake = mailbox(3000);
    fake.set_fetch_delay(Duration::from_secs(1));
    let mut r = start(fake, None);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    r.fake
        .add(meta(3001, 3001, 3001, Flags::empty(), &["\\Inbox"]));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(new_mail(&drain(&mut r.rx)), vec![3001]);
    let windows = r
        .fake
        .fetch_meta_calls()
        .iter()
        .filter(|(f, range)| *f == SpecialUse::All && *range.end() <= 3000)
        .count();
    assert!(windows < 6, "initial sync still running: {windows} windows");
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_published_before_deep_reconcile() {
    let mut r = start(mailbox(20_000), None);
    tokio::time::sleep(MIN).await;
    drain(&mut r.rx);
    // From here a shallow pass takes ~3 s and a reconcile ~2 s more.
    r.fake.set_fetch_delay(Duration::from_secs(1));
    r.fake
        .add(meta(20_001, 20_001, 20_001, Flags::empty(), &["\\Inbox"]));
    r.handle.wake_now(); // a wake also asks for a deep reconcile
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert_eq!(new_mail(&drain(&mut r.rx)), vec![20_001]);
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_during_deep_reconcile_published_within_seconds() {
    // The startup and wake reconcile takes minutes on a large mailbox; mail
    // that arrives while it runs must not wait for its end.
    let mut r = start(mailbox(60_000), None);
    tokio::time::sleep(MIN).await;
    r.fake.set_fetch_delay(Duration::from_secs(1));
    r.handle.wake_now();
    // Past the shallow pass and into the reconcile's flag chunks.
    tokio::time::sleep(Duration::from_secs(6)).await;
    drain(&mut r.rx);
    let before = r.fake.fetch_changed_calls().len();
    r.fake
        .add(meta(60_001, 60_001, 60_001, Flags::empty(), &["\\Inbox"]));
    // One reconcile step to finish, then SELECT and the new headers; not
    // the shallow pass's six CHANGEDSINCE chunks of 1 s each.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(new_mail(&drain(&mut r.rx)), vec![60_001]);
    assert!(
        r.fake.fetch_changed_calls().len() > before,
        "the reconcile was not running when the mail came"
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_not_stuck_behind_body_backlog() {
    let mut fake = mailbox(100);
    for uid in 1..=100 {
        fake.set_raw(uid, format!("Subject: m{uid}\r\n\r\nbody\r\n").into_bytes());
    }
    fake.set_fetch_delay(Duration::from_secs(1));
    let mut r = start(fake, None);
    // Headers take a few seconds; then bodies, 1 s each.
    tokio::time::sleep(Duration::from_secs(5)).await;
    drain(&mut r.rx);
    r.fake
        .add(meta(101, 101, 101, Flags::empty(), &["\\Inbox"]));
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        new_mail(&drain(&mut r.rx)),
        vec![101],
        "a body slice of 25 would take 25 s"
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn wake_now_triggers_immediate_shallow() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    r.fake.set_idle_blind(true);
    tokio::time::sleep(MIN / 2).await;
    drain(&mut r.rx);
    r.fake.add(meta(4, 4, 4, Flags::empty(), &["\\Inbox"]));
    r.handle.wake_now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(new_mail(&drain(&mut r.rx)), vec![4]);
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn promotion_is_categorised_when_new_mail_is_announced() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    drain(&mut r.rx);
    r.fake.set_category(4, "promotions");
    r.fake.add(meta(4, 4, 4, Flags::empty(), &["\\Inbox"]));
    while !matches!(r.rx.recv().await.unwrap(), CoreEvent::NewMail(ids) if ids == [4]) {}
    let store = Store::open(&r.db).unwrap();
    let promotions = store
        .list_threads(1, View::Inbox(Category::Promotions), None, 10)
        .unwrap();
    assert_eq!(
        promotions.iter().map(|t| t.thrid).collect::<Vec<_>>(),
        vec![4]
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn wake_now_replaces_both_connections() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    assert_eq!(r.connects.load(Ordering::SeqCst), 2);
    // The IDLE connection died in sleep: it reports nothing any more.
    r.fake.hang_idle();
    tokio::time::sleep(Duration::from_secs(1)).await;
    r.handle.wake_now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(r.connects.load(Ordering::SeqCst), 4);
    drain(&mut r.rx);
    r.fake.add(meta(4, 4, 4, Flags::empty(), &["\\Inbox"]));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(new_mail(&drain(&mut r.rx)), vec![4], "IDLE works again");
    assert_eq!(r.connects.load(Ordering::SeqCst), 4, "one reconnect each");
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn wake_now_starts_the_backoff_over() {
    let mut r = start(
        FakeImap::new(),
        Some(|| CoreError::Io(std::io::ErrorKind::NetworkUnreachable.into())),
    );
    tokio::time::sleep(30 * MIN).await; // backoff at its maximum
    r.handle.wake_now();
    tokio::time::sleep(Duration::from_secs(2)).await;
    // The network comes back a few seconds after the wake.
    r.healed.store(true, Ordering::SeqCst);
    drain(&mut r.rx);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(
        drain(&mut r.rx)
            .iter()
            .any(|e| matches!(e, CoreEvent::SyncStatus(h) if h.connected)),
        "the worker still backs off"
    );
    assert!(!r.fake.idle_calls().is_empty(), "IDLE still backs off");
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn new_mail_event_emitted_once() {
    let mut r = start(mailbox(5), None);
    tokio::time::sleep(MIN).await;
    assert!(
        new_mail(&drain(&mut r.rx)).is_empty(),
        "initial sync is not new mail"
    );
    r.fake.add(meta(6, 6, 6, Flags::empty(), &["\\Inbox"]));
    r.fake.add(meta(7, 7, 7, Flags::empty(), &[])); // archived: no notification
    tokio::time::sleep(10 * MIN).await;
    let events = drain(&mut r.rx);
    assert_eq!(new_mail(&events), vec![6]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, CoreEvent::ThreadsChanged(t) if t.contains(&6)))
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn auth_required_emitted_on_invalid_grant_and_loop_pauses() {
    let mut r = start(
        FakeImap::new(),
        Some(|| CoreError::Auth(AuthError::InvalidGrant)),
    );
    tokio::time::sleep(30 * MIN).await;
    let events = drain(&mut r.rx);
    assert!(events.iter().any(|e| matches!(e, CoreEvent::AuthRequired)));
    let told = problems(&events);
    assert!(!told.is_empty());
    assert!(told.iter().all(|p| *p == Some(SyncProblem::SignedOut)));
    let paused_at = r.connects.load(Ordering::SeqCst);
    assert!(paused_at <= 2, "no retry loop: {paused_at} connects");
    r.handle.wake_now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        r.connects.load(Ordering::SeqCst) > paused_at,
        "wake retries"
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn bodies_download_in_background() {
    let mut fake = mailbox(3);
    for uid in 1..=3 {
        fake.set_raw(
            uid,
            format!("Subject: m{uid}\r\n\r\nbody {uid}\r\n").into_bytes(),
        );
    }
    let r = start(fake, None);
    tokio::time::sleep(MIN).await;
    assert_eq!(r.fake.fetch_raw_uids(), vec![3, 2, 1]);
    r.handle.shutdown().await;
}

impl Run {
    /// Archives a thread from the UI side (own connection) and tells the
    /// worker.
    fn archive(&self, thrid: u64) {
        let mut ui = Store::open(&self.db).unwrap();
        let acct = ui.first_account().unwrap().unwrap().0;
        let a = ui
            .apply_action(acct, thrid, Scope::Mail, Action::Archive)
            .unwrap();
        assert_eq!(a.ops.len(), 1);
        self.ops_queued.notify_one();
    }
}

#[tokio::test(start_paused = true)]
async fn delete_forever_also_deletes_the_file() {
    let mut fake = mailbox(1);
    fake.set_raw(1, b"Subject: a\r\n\r\nsecret".to_vec());
    fake.move_to(1, SpecialUse::Trash);
    let r = start(fake, None);
    tokio::time::sleep(MIN).await;
    let mut store = Store::open(&r.db).unwrap();
    let blobs = BlobStore::open_readonly(r.db.with_file_name("blobs"));
    let file = store.raw_blob(1, 1).unwrap().expect("downloaded");
    assert!(blobs.exists(&file));
    store
        .apply_action(1, 1, Scope::Trash, Action::DeleteForever)
        .unwrap();
    r.ops_queued.notify_one();
    tokio::time::sleep(MIN).await;
    assert!(!blobs.exists(&file));
}

#[tokio::test(start_paused = true)]
async fn queued_op_reaches_server_within_one_pass() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    r.fake.clear_calls();
    r.archive(2);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let writes = r.fake.write_calls();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].starts_with("STORE_LABELS All"), "{writes:?}");
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn op_notify_stops_body_slice() {
    let mut fake = mailbox(100);
    for uid in 1..=100 {
        fake.set_raw(uid, format!("Subject: m{uid}\r\n\r\nbody\r\n").into_bytes());
    }
    fake.set_fetch_delay(Duration::from_secs(1));
    let r = start(fake, None);
    // Headers done; a slice of 25 bodies at 1 s each is running.
    tokio::time::sleep(Duration::from_secs(8)).await;
    r.archive(50);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        r.fake.write_calls().len(),
        1,
        "the slice would take ~20 s more"
    );
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn changes_of_a_failed_pass_are_announced() {
    let mut r = start(mailbox(3), None);
    tokio::time::sleep(MIN).await;
    drain(&mut r.rx);
    // The next pass stores the label change of All Mail, then loses the
    // connection when it selects the next folder: the fifth call, after a
    // new IDLE, two SELECTs of All Mail and the CHANGEDSINCE fetch.
    r.fake.set_labels(2, &[]);
    r.fake.fail_after(4);
    tokio::time::sleep(3 * MIN).await;
    assert_eq!(r.connects.load(Ordering::SeqCst), 3, "the pass failed");
    assert!(
        drain(&mut r.rx)
            .iter()
            .any(|e| matches!(e, CoreEvent::ThreadsChanged(_)))
    );
    r.handle.shutdown().await;
}

/// Real time: the outbox runs on wall-clock seconds.
#[tokio::test]
async fn scheduler_wakes_for_due_send() {
    use roligmail_core::compose::Draft;
    use roligmail_core::compose::mime::build;

    let r = start(mailbox(1), None);
    let mut store = Store::open(&r.db).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    let blobs = BlobStore::new(r._dir.path().join("blobs"));
    let draft = Draft {
        to: vec!["bob@example.com".into()],
        subject: "Hi".into(),
        html: "<p>x</p>".into(),
        ..Draft::default()
    };
    let id = store.save_draft(acct, &draft).unwrap().id;
    let built = build(&draft, "user@example.com", &blobs, 0).unwrap();
    let raw = blobs.put(&built.raw).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    store
        .enqueue_send(acct, id, 1, &built, &raw, now + 1)
        .unwrap();
    // What `MailService::send` does; no IDLE change follows.
    r.ops_queued.notify_one();
    for _ in 0..40 {
        if !r.smtp.sent().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(r.smtp.sent().len(), 1, "sent within 4 s of queueing");
    r.handle.shutdown().await;
}

/// Real time: the outbox runs on wall-clock seconds. A send queued with
/// an undo window cuts the running step short, but the next pass finds it
/// not due yet; when the window ends, the long step must stop again.
#[tokio::test]
async fn due_send_stops_body_slice() {
    use roligmail_core::compose::Draft;
    use roligmail_core::compose::mime::build;

    let mut fake = mailbox(100);
    for uid in 1..=100 {
        fake.set_raw(uid, format!("Subject: m{uid}\r\n\r\nbody\r\n").into_bytes());
    }
    fake.set_fetch_delay(Duration::from_secs(1));
    let r = start(fake, None);
    // Headers done; a slice of 25 bodies at 1 s each is running.
    tokio::time::sleep(Duration::from_secs(8)).await;
    let mut store = Store::open(&r.db).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    let blobs = BlobStore::new(r._dir.path().join("blobs"));
    let draft = Draft {
        to: vec!["bob@example.com".into()],
        subject: "Hi".into(),
        html: "<p>x</p>".into(),
        ..Draft::default()
    };
    let id = store.save_draft(acct, &draft).unwrap().id;
    let built = build(&draft, "user@example.com", &blobs, 0).unwrap();
    let raw = blobs.put(&built.raw).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    store
        .enqueue_send(acct, id, 1, &built, &raw, now + 3)
        .unwrap();
    r.ops_queued.notify_one();
    for _ in 0..80 {
        if !r.smtp.sent().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        r.smtp.sent().len(),
        1,
        "due in 3 s; a new 25-body slice would hold it ~25 s"
    );
    r.handle.shutdown().await;
}

/// Real time. While Gmail cannot be reached no pass gets to the outbox;
/// a due mail must not sit there unseen.
#[tokio::test]
async fn due_send_while_offline_tells_the_user() {
    use roligmail_core::compose::Draft;
    use roligmail_core::compose::mime::build;

    let mut r = start(
        mailbox(1),
        Some(|| CoreError::Io(std::io::ErrorKind::ConnectionRefused.into())),
    );
    let mut store = Store::open(&r.db).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    let blobs = BlobStore::new(r._dir.path().join("blobs"));
    let draft = Draft {
        to: vec!["bob@example.com".into()],
        subject: "Hi".into(),
        html: "<p>x</p>".into(),
        ..Draft::default()
    };
    let id = store.save_draft(acct, &draft).unwrap().id;
    let built = build(&draft, "user@example.com", &blobs, 0).unwrap();
    let raw = blobs.put(&built.raw).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    store.enqueue_send(acct, id, 1, &built, &raw, now).unwrap();
    let mut told = false;
    for _ in 0..40 {
        told |= drain(&mut r.rx)
            .iter()
            .any(|e| matches!(e, CoreEvent::SendRetrying { draft_id, .. } if *draft_id == id.0));
        if told {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(told, "no word on the queued mail within 4 s");
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn status_names_a_keychain_error_until_sync_works() {
    let mut r = start(
        mailbox(1),
        Some(|| CoreError::Auth(AuthError::Keychain("locked".into()))),
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        problems(&drain(&mut r.rx)),
        [Some(SyncProblem::Keychain("locked".into()))],
        "the first failure says why"
    );
    r.healed.store(true, Ordering::SeqCst);
    tokio::time::sleep(MIN).await;
    assert_eq!(problems(&drain(&mut r.rx)).last(), Some(&None));
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn downloaded_body_refreshes_the_row() {
    let mut r = start(mailbox(1), None);
    tokio::time::sleep(MIN).await;
    drain(&mut r.rx);
    r.fake.set_fetch_delay(Duration::from_secs(1));
    r.fake
        .set_raw(2, b"Subject: s\r\n\r\nsnippet text\r\n".to_vec());
    r.fake
        .add(meta(2, 7, 2, Flags::empty(), &["\\Inbox", "\\Sent"]));
    // Headers first, the body a second later. Read the store at each event,
    // as the list does.
    let store = Store::open(&r.db).unwrap();
    let mut seen = Vec::new();
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_secs(5), r.rx.recv()).await {
        if matches!(&e, CoreEvent::ThreadsChanged(ids) if ids.contains(&7)) {
            let rows = store
                .list_threads(1, View::Inbox(Category::Primary), None, 10)
                .unwrap();
            seen.push(rows[0].snippet.clone());
        }
    }
    assert_eq!(
        seen.last().cloned().flatten().as_deref(),
        Some("snippet text"),
        "{seen:?}"
    );
    r.handle.shutdown().await;
}

/// Gmail can add `\Inbox` to a mail to oneself after the mail is in All
/// Mail, without an IDLE notice. Real time: the outbox runs on wall-clock
/// seconds.
#[tokio::test]
async fn late_inbox_label_is_seen_soon_after_a_send() {
    use roligmail_core::compose::Draft;
    use roligmail_core::compose::mime::build;

    let mut fake = mailbox(1);
    fake.set_idle_blind(true);
    let mut r = start(fake, None);
    let mut store = Store::open(&r.db).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    let blobs = BlobStore::new(r._dir.path().join("blobs"));
    let draft = Draft {
        to: vec!["user@example.com".into()],
        html: "<p>x</p>".into(),
        ..Draft::default()
    };
    let id = store.save_draft(acct, &draft).unwrap().id;
    let built = build(&draft, "user@example.com", &blobs, 0).unwrap();
    let raw = blobs.put(&built.raw).unwrap();
    store.enqueue_send(acct, id, 1, &built, &raw, 0).unwrap();
    r.ops_queued.notify_one();
    while r.smtp.sent().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    r.fake.add(meta(2, 7, 2, Flags::empty(), &["\\Sent"]));
    r.fake.set_labels(2, &["\\Sent", "\\Inbox"]);
    drain(&mut r.rx);
    let seen = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if let CoreEvent::ThreadsChanged(ids) = r.rx.recv().await.unwrap()
                && ids.contains(&7)
            {
                return;
            }
        }
    });
    assert!(seen.await.is_ok(), "not left to the 2 min poll");
    r.handle.shutdown().await;
}

/// Real time: uploads run on wall-clock seconds.
#[tokio::test]
async fn closed_draft_is_uploaded_without_waiting_for_the_next_sync() {
    use roligmail_core::compose::Draft;

    let mut r = start(mailbox(1), None);
    let mut store = Store::open(&r.db).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    // Let the first passes end, so only the notice below can start one.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let draft = Draft {
        subject: "Hi".into(),
        html: "<p>x</p>".into(),
        updated_at: now,
        ..Draft::default()
    };
    let id = store.save_draft(acct, &draft).unwrap().id;
    r.draft_saved.notify_one();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(r.fake.drafts().is_empty(), "the user may still be typing");
    drain(&mut r.rx);

    store.upload_draft_now(acct, id, now).unwrap();
    r.draft_saved.notify_one();
    for _ in 0..40 {
        if store.draft_sync(acct, id).unwrap().synced {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(r.fake.drafts().len(), 1);
    assert!(store.draft_sync(acct, id).unwrap().synced);
    assert!(drain(&mut r.rx).contains(&CoreEvent::DraftsChanged));
    r.handle.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn status_has_the_text_of_any_other_error() {
    let mut r = start(mailbox(1), Some(|| CoreError::Imap("no route".into())));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        problems(&drain(&mut r.rx)),
        [Some(SyncProblem::Failed("imap error: no route".into()))]
    );
    r.handle.shutdown().await;
}
