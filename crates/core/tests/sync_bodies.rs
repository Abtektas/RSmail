mod common;

use common::{fixture, meta};
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobStore;
use roligmail_core::store::{BodyState, Flags};
use roligmail_core::sync::bodies::{self, ByteBudget};
use roligmail_core::sync::initial;
use roligmail_core::testing::FakeImap;

fn eml(subject: &str, body: &str) -> Vec<u8> {
    format!(
        "From: a@example.com\r\nTo: b@example.org\r\nSubject: {subject}\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

#[tokio::test]
async fn bodies_newest_first_and_budget_respected() {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut imap = FakeImap::new();
    for i in 1..=5u64 {
        imap.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"])); // size 1000
        imap.set_raw(i as u32, eml(&format!("m{i}"), &"x".repeat(900)));
    }
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();

    let mut budget = ByteBudget::daily(2500);
    let n = bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut budget)
        .await
        .unwrap();
    assert_eq!(n, 2);
    assert_eq!(imap.fetch_raw_uids(), vec![5, 4]);
    assert_eq!(f.store.body_state(f.acct, 5).unwrap(), BodyState::Ready);
    assert_eq!(f.store.body_state(f.acct, 3).unwrap(), BodyState::None);

    // The day's usage is persisted: a new budget object does not reset it.
    let mut again = ByteBudget::daily(2500);
    let n = bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut again)
        .await
        .unwrap();
    assert_eq!(n, 0);

    // A later run with room skips what is ready.
    imap.clear_calls();
    let mut big = ByteBudget::daily(1_000_000);
    let n = bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut big)
        .await
        .unwrap();
    assert_eq!(n, 3);
    assert_eq!(imap.fetch_raw_uids(), vec![3, 2, 1]);
}

#[tokio::test]
async fn failed_parse_sets_failed_keeps_raw() {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut imap = FakeImap::new();
    imap.add(meta(1, 1, 1, Flags::empty(), &[]));
    imap.set_raw(1, Vec::new());
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    let mut budget = ByteBudget::daily(1_000_000);
    bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut budget)
        .await
        .unwrap();
    assert_eq!(f.store.body_state(f.acct, 1).unwrap(), BodyState::Failed);
    let h = f.store.raw_blob(f.acct, 1).unwrap().unwrap();
    assert!(blobs.exists(&h));
}

#[tokio::test]
async fn html_only_body_searchable() {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut imap = FakeImap::new();
    imap.add(meta(1, 1, 1, Flags::empty(), &[]));
    imap.set_raw(
        1,
        b"From: a@example.com\r\nSubject: x\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
          <p>Kampanya <b>\xc4\xb0ND\xc4\xb0R\xc4\xb0M</b></p>\r\n"
            .to_vec(),
    );
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    let mut budget = ByteBudget::daily(1_000_000);
    bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut budget)
        .await
        .unwrap();
    assert_eq!(f.store.search(f.acct, "indirim", 10).unwrap(), vec![1]);
}

#[tokio::test]
async fn attachments_indexed() {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut imap = FakeImap::new();
    imap.add(meta(1, 1, 1, Flags::empty(), &[]));
    let raw = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/winmail-tnef.eml"
    ))
    .unwrap();
    imap.set_raw(1, raw);
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    let mut budget = ByteBudget::daily(1_000_000);
    bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut budget)
        .await
        .unwrap();
    let parts = f.store.parts(f.acct, 1).unwrap();
    assert!(
        parts
            .iter()
            .any(|p| p.filename.as_deref() == Some("winmail.dat"))
    );
}

/// Downloads three mails, the first of which fails with `e`: the result, and
/// how many are ready and how many failed.
async fn download_with(e: CoreError) -> (Result<u32, CoreError>, usize, usize) {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut imap = FakeImap::new();
    for id in 1..=3u64 {
        imap.add(meta(id, id, id as i64, Flags::empty(), &[]));
        imap.set_raw(id as u32, b"Subject: a\r\n\r\nb".to_vec());
    }
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    imap.fail_command("FETCH_RAW", e);
    let mut budget = ByteBudget::daily(1_000_000);
    let r = bodies::run(&mut imap, &mut f.store, &blobs, f.acct, &mut budget).await;
    let count = |state| {
        (1..=3)
            .filter(|id| f.store.body_state(f.acct, *id).unwrap() == state)
            .count()
    };
    (r, count(BodyState::Ready), count(BodyState::Failed))
}

#[tokio::test]
async fn a_refused_mail_does_not_stop_the_others() {
    let (r, ready, failed) = download_with(CoreError::Rejected("no".into())).await;
    assert_eq!((r.unwrap(), ready, failed), (2, 2, 1));
}

#[tokio::test]
async fn a_lost_connection_marks_no_mail_as_failed() {
    let (r, ready, failed) = download_with(CoreError::Imap("connection closed".into())).await;
    assert!(matches!(r, Err(CoreError::Imap(_))), "{r:?}");
    assert_eq!((ready, failed), (0, 0));
}
