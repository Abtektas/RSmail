mod common;

use common::meta;
use rsmail_core::CoreError;
use rsmail_core::service::MailService;
use rsmail_core::store::{Category, Flags, Store, View};
use rsmail_core::testing::FakeImap;
use std::time::Duration;

fn mailbox() -> FakeImap {
    let mut fake = FakeImap::new();
    for i in 1..=3u64 {
        fake.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
        fake.set_raw(
            i as u32,
            format!("From: a@example.com\r\nSubject: Subject {i}\r\n\r\nBody number {i}\r\n")
                .into_bytes(),
        );
    }
    fake
}

fn service(dir: &tempfile::TempDir, fake: &FakeImap) -> MailService<FakeImap> {
    let shared = fake.clone();
    MailService::with_connector(dir.path(), "user@example.com", move || {
        let c = shared.clone();
        async move { Ok::<_, CoreError>(c) }
    })
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn list_after_sync_returns_threads() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    let handle = svc.start_sync().unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let threads = svc
        .list_threads(View::Inbox(Category::Primary), None, 50)
        .unwrap();
    assert_eq!(
        threads.iter().map(|t| t.thrid).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    let detail = svc.get_thread(2).unwrap();
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].subject, "Subject 2");
    handle.shutdown().await;
    assert!(svc.health().unwrap().last_success_at.is_some());
}

#[tokio::test]
async fn get_message_body_fetches_on_demand() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert!(
        fake.fetch_raw_uids().is_empty(),
        "sync_once fetches headers only"
    );
    let body = svc.get_message_body(2).await.unwrap();
    assert!(body.text.unwrap().contains("Body number 2"));
    assert_eq!(fake.fetch_raw_uids(), vec![2]);
    // Second time it comes from the blob store.
    svc.get_message_body(2).await.unwrap();
    assert_eq!(fake.fetch_raw_uids(), vec![2]);
}

#[tokio::test]
async fn search_falls_back_to_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_search_result("from:boss has:attachment", &[3]);
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    // Local hit only: enough results, no server round trip.
    assert_eq!(svc.search("subject 1", 1).await.unwrap(), vec![1]);
    // No local hit: Gmail's own search answers.
    assert_eq!(
        svc.search("from:boss has:attachment", 10).await.unwrap(),
        vec![3]
    );
}

#[tokio::test(start_paused = true)]
async fn readonly_open_does_not_block_writer() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    for i in 4..=600u64 {
        fake.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
    }
    let svc = service(&dir, &fake);
    let handle = svc.start_sync().unwrap();
    let reader = Store::open_readonly(&svc.db_path()).unwrap();
    for _ in 0..20 {
        reader
            .list_threads(svc.account(), View::All, None, 100)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        reader
            .list_threads(svc.account(), View::All, None, 1000)
            .unwrap()
            .len(),
        600
    );
    handle.shutdown().await;
}
