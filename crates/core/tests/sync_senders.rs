//! Rows stored before the sender columns existed get them filled in.

mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobStore;
use roligmail_core::events::{CoreEvent, EventBus};
use roligmail_core::gmail::SpecialUse;
use roligmail_core::mime;
use roligmail_core::smtp::NoSmtp;
use roligmail_core::store::{Flags, MessageMeta, Sender, Store};
use roligmail_core::sync::initial;
use roligmail_core::sync::scheduler::{Outbound, Scheduler, SchedulerConfig};
use roligmail_core::sync::senders::{self, SenderCursor};
use roligmail_core::testing::FakeImap;
use std::sync::Arc;
use std::time::Duration;

const SPOOF: &str = r#"=?utf-8?q?PayPal_"?= <service@paypal.com>," <x@evil.example>"#;

/// A message as the server answers for it now.
fn ann(id: u64) -> MessageMeta {
    let mut m = meta(id, id, id as i64, Flags::empty(), &["\\Inbox"]);
    m.from = "Ann <a@x.no>".into();
    m.from_name = Some("Ann".into());
    m.from_email = Some("a@x.no".into());
    m
}

fn eml(from: &str) -> Vec<u8> {
    format!("From: {from}\r\nSubject: s\r\n\r\nhello\r\n").into_bytes()
}

fn blobs(f: &Fixture) -> BlobStore {
    BlobStore::new(f.dir.path().join("blobs"))
}

async fn synced(imap: &mut FakeImap) -> Fixture {
    let mut f = fixture();
    initial::run(imap, &mut f.store, f.acct, 500).await.unwrap();
    imap.clear_calls();
    f
}

fn give_body(f: &mut Fixture, id: u64, raw: &[u8]) {
    let hash = blobs(f).put(raw).unwrap();
    f.store
        .store_body(f.acct, id, &hash, raw.len() as u64, &mime::parse(raw))
        .unwrap();
}

/// Takes the database back to schema 4, from before the sender columns,
/// and opens it again, which migrates it.
fn upgrade_from_v4(f: Fixture) -> Fixture {
    let path = f.dir.path().join("mail.db");
    drop(f.store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(common::UNDO_V10_TO_V8).unwrap();
    conn.execute_batch(
        "DROP INDEX messages_sender_unchecked;
             ALTER TABLE messages DROP COLUMN sender_checked;
             ALTER TABLE messages DROP COLUMN from_email;
             ALTER TABLE messages DROP COLUMN from_name;
             PRAGMA user_version = 4;",
    )
    .unwrap();
    drop(conn);
    Fixture {
        store: Store::open(&path).unwrap(),
        ..f
    }
}

fn from(f: &Fixture, id: u64) -> Sender {
    f.store.thread_messages(f.acct, id).unwrap().remove(0).from
}

/// Runs a new cursor to its end; returns the threads changed.
async fn backfill(f: &mut Fixture, imap: &mut FakeImap) -> Vec<u64> {
    let blobs = blobs(f);
    let mut cur = SenderCursor::default();
    let mut changed = Vec::new();
    for _ in 0..100 {
        let (threads, done) = senders::step(imap, &mut f.store, &blobs, f.acct, &mut cur)
            .await
            .unwrap();
        changed.extend(threads);
        if done {
            changed.sort_unstable();
            return changed;
        }
    }
    panic!("the backfill does not end");
}

#[tokio::test]
async fn upgraded_rows_filled_from_blobs_then_headers() {
    let mut imap = FakeImap::new();
    for id in 1..=3 {
        imap.add(ann(id));
    }
    let mut f = synced(&mut imap).await;
    give_body(&mut f, 1, &eml("Ann <a@x.no>"));
    let mut f = upgrade_from_v4(f);
    for id in 1..=3 {
        let s = from(&f, id);
        assert_eq!((s.name, s.address), (None, None));
        assert_eq!(s.raw, "Ann <a@x.no>");
    }

    assert_eq!(backfill(&mut f, &mut imap).await, vec![1, 2, 3]);
    for id in 1..=3 {
        let s = from(&f, id);
        assert_eq!(s.name.as_deref(), Some("Ann"));
        assert_eq!(s.address.as_deref(), Some("a@x.no"));
    }
    // Only the rows without a blob were asked for.
    assert_eq!(imap.fetch_meta_calls(), vec![(SpecialUse::All, 2..=3)]);
    // The body stays searchable.
    assert_eq!(f.store.search(f.acct, "hello", 10).unwrap(), vec![1]);

    // Nothing is left for a second run, also after a restart.
    imap.clear_calls();
    assert!(backfill(&mut f, &mut imap).await.is_empty());
    assert!(imap.select_calls().is_empty());
}

#[tokio::test]
async fn unclear_from_gets_no_address_and_is_checked_once() {
    let mut imap = FakeImap::new();
    for id in 1..=2 {
        let mut m = meta(id, id, id as i64, Flags::empty(), &["\\Inbox"]);
        // What an older version stored: the parser's loose reading.
        m.from = "PayPal <service@paypal.com>".into();
        imap.add(m);
    }
    let mut f = synced(&mut imap).await;
    give_body(&mut f, 1, &eml(SPOOF));
    let mut f = upgrade_from_v4(f);
    // The server's answer, read by the current rules.
    let mut m = meta(2, 2, 2, Flags::empty(), &["\\Inbox"]);
    m.from = SPOOF.into();
    imap.add(m);

    backfill(&mut f, &mut imap).await;
    for id in 1..=2 {
        let s = from(&f, id);
        assert_eq!((s.name, s.address), (None, None), "message {id}");
        assert_eq!(s.raw, SPOOF, "message {id}");
    }
    imap.clear_calls();
    backfill(&mut f, &mut imap).await;
    assert!(imap.select_calls().is_empty());
}

#[tokio::test]
async fn damaged_blob_falls_back_to_the_server() {
    let mut imap = FakeImap::new();
    imap.add(ann(1));
    let mut f = synced(&mut imap).await;
    give_body(&mut f, 1, &eml("Ann <a@x.no>"));
    let hash = f.store.raw_blob(f.acct, 1).unwrap().unwrap();
    blobs(&f).remove(&hash).unwrap();
    let mut f = upgrade_from_v4(f);
    assert_eq!(backfill(&mut f, &mut imap).await, vec![1]);
    assert_eq!(from(&f, 1).address.as_deref(), Some("a@x.no"));
}

#[tokio::test]
async fn header_windows_are_bounded_and_missing_answers_retried_later() {
    let mut imap = FakeImap::new();
    for id in [1, 2, 600, 1200] {
        imap.add(ann(id));
    }
    let mut f = upgrade_from_v4(synced(&mut imap).await);
    imap.expunge(600);
    assert_eq!(backfill(&mut f, &mut imap).await, vec![1, 2, 1200]);
    let ranges: Vec<_> = imap.fetch_meta_calls().into_iter().map(|c| c.1).collect();
    assert_eq!(ranges, vec![1200..=1200, 600..=600, 1..=2]);

    // No answer: still unchecked, so a later run asks for it alone.
    imap.clear_calls();
    imap.add(ann(600));
    assert_eq!(backfill(&mut f, &mut imap).await, vec![600]);
    assert_eq!(imap.fetch_meta_calls().len(), 1);
}

#[tokio::test]
async fn failed_window_does_not_block_the_next() {
    let mut imap = FakeImap::new();
    for id in [1, 1000] {
        imap.add(ann(id));
    }
    let mut f = upgrade_from_v4(synced(&mut imap).await);
    let blobs = blobs(&f);
    let mut cur = SenderCursor::default();
    imap.fail_after(1); // the select succeeds, the fetch does not
    senders::step(&mut imap, &mut f.store, &blobs, f.acct, &mut cur)
        .await
        .unwrap_err();
    let (threads, _) = senders::step(&mut imap, &mut f.store, &blobs, f.acct, &mut cur)
        .await
        .unwrap();
    assert_eq!(threads, vec![1]);
    assert_eq!(backfill(&mut f, &mut imap).await, vec![1000]);
}

#[tokio::test]
async fn header_refetch_changes_only_the_sender() {
    let mut imap = FakeImap::new();
    imap.add(ann(1));
    let mut f = upgrade_from_v4(synced(&mut imap).await);
    imap.set_labels(1, &["\\Starred"]);
    backfill(&mut f, &mut imap).await;
    // The label change is the incremental sync's to find and report.
    let inbox = f.store.with_label(f.acct, &[1], "\\Inbox").unwrap();
    assert_eq!(inbox, vec![1]);
}

#[tokio::test(start_paused = true)]
async fn scheduler_fills_an_upgraded_mailbox() {
    let mut imap = FakeImap::new();
    for id in [1, 2, 1000] {
        imap.add(ann(id));
    }
    let f = upgrade_from_v4(synced(&mut imap).await);
    let path = f.dir.path().join("mail.db");
    let bus = EventBus::new();
    let mut rx = bus.subscribe();
    let conn = imap.clone();
    let handle = Scheduler::spawn(
        SchedulerConfig::default(),
        f.acct,
        move || {
            let conn = conn.clone();
            async move { Ok::<_, CoreError>(conn) }
        },
        f.store,
        BlobStore::new(f.dir.path().join("blobs")),
        bus,
        Arc::default(),
        Outbound {
            smtp: Arc::new(NoSmtp),
            from: "user@example.com".into(),
            draft_saved: Arc::default(),
        },
    );
    tokio::time::sleep(Duration::from_secs(30)).await;
    handle.shutdown().await;

    let store = Store::open_readonly(&path).unwrap();
    for id in [1, 2, 1000] {
        let m = store.thread_messages(f.acct, id).unwrap().remove(0);
        assert_eq!(m.from.address.as_deref(), Some("a@x.no"), "message {id}");
    }
    let mut changed = Vec::new();
    while let Ok(e) = rx.try_recv() {
        if let CoreEvent::ThreadsChanged(t) = e {
            changed.extend(t);
        }
    }
    assert!([1, 2, 1000].iter().all(|t| changed.contains(t)));
}
