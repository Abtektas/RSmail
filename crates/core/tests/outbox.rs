mod common;

use common::{Fixture, fixture};
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobStore;
use roligmail_core::compose::mime::{ComposeError, build};
use roligmail_core::compose::{Draft, DraftId, DraftKind};
use roligmail_core::events::{CoreEvent, EventBus};
use roligmail_core::outbox::send_due;
use roligmail_core::smtp::SmtpError;
use roligmail_core::store::OutboxId;
use roligmail_core::testing::{FakeImap, FakeSmtp};
use tokio::sync::broadcast::Receiver;

const FROM: &str = "burak@x.com";

struct Env {
    f: Fixture,
    _dir: tempfile::TempDir,
    blobs: BlobStore,
    imap: FakeImap,
    smtp: FakeSmtp,
    bus: EventBus,
    rx: Receiver<CoreEvent>,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let bus = EventBus::new();
    let rx = bus.subscribe();
    Env {
        f: fixture(),
        blobs: BlobStore::new(dir.path().join("blobs")),
        _dir: dir,
        imap: FakeImap::new(),
        smtp: FakeSmtp::new(),
        bus,
        rx,
    }
}

/// Saves a draft and queues it with the undo window ending at `due`.
fn queue(e: &mut Env, due: i64) -> (DraftId, OutboxId, String) {
    let d = Draft {
        id: None,
        kind: DraftKind::New,
        to: vec!["alice@example.com".into()],
        cc: vec![],
        bcc: vec!["gizli@example.com".into()],
        subject: "Selam".into(),
        html: "<p>hi</p>".into(),
        text: String::new(),
        in_reply_to: None,
        references: None,
        forward_of: None,
        attachments: vec![],
        updated_at: 1,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    };
    let draft = e.f.store.save_draft(e.f.acct, &d).unwrap().id;
    let built = build(&d, FROM, &e.blobs, 0).unwrap();
    let blob = e.blobs.put(&built.raw).unwrap();
    let id =
        e.f.store
            .enqueue_send(e.f.acct, draft, 1, &built, &blob, due)
            .unwrap();
    // Gmail does not have it unless a test says so.
    e.imap
        .set_search_result(&search_key(&built.message_id), &[]);
    (draft, id, built.message_id)
}

async fn run(e: &mut Env, now: i64) -> u32 {
    send_due(
        &mut e.imap,
        &e.smtp,
        &mut e.f.store,
        &e.blobs,
        e.f.acct,
        FROM,
        &e.bus,
        now,
    )
    .await
    .unwrap()
}

fn events(rx: &mut Receiver<CoreEvent>) -> Vec<CoreEvent> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn search_key(message_id: &str) -> String {
    format!(
        "rfc822msgid:{}",
        message_id.trim_matches(|c| c == '<' || c == '>')
    )
}

#[tokio::test]
async fn sends_after_window() {
    let mut e = env();
    let (draft, _, _) = queue(&mut e, 110);
    assert_eq!(run(&mut e, 109).await, 0);
    assert!(e.smtp.sent().is_empty());
    assert_eq!(run(&mut e, 110).await, 1);
    let sent = e.smtp.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].rcpt, ["alice@example.com", "gizli@example.com"]);
    assert_eq!(sent[0].from, FROM);
    assert!(e.f.store.get_draft(e.f.acct, draft).unwrap().is_none());
    assert!(events(&mut e.rx).contains(&CoreEvent::Sent { draft_id: draft.0 }));
    // Nothing left to send.
    assert_eq!(run(&mut e, 500).await, 0);
}

#[tokio::test]
async fn draft_hidden_while_queued() {
    let mut e = env();
    queue(&mut e, 110);
    assert!(e.f.store.list_drafts(e.f.acct).unwrap().is_empty());
}

#[tokio::test]
async fn cancel_before_due_keeps_draft() {
    let mut e = env();
    let (draft, id, _) = queue(&mut e, 110);
    assert!(e.f.store.cancel_send(e.f.acct, id).unwrap());
    assert_eq!(run(&mut e, 200).await, 0);
    assert!(e.smtp.sent().is_empty());
    let listed = e.f.store.list_drafts(e.f.acct).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, Some(draft));
    assert!(
        !e.f.store.cancel_send(e.f.acct, id).unwrap(),
        "second cancel is a no-op"
    );
}

#[tokio::test]
async fn cancel_loses_to_started_send() {
    let mut e = env();
    let (_, id, _) = queue(&mut e, 110);
    assert!(e.f.store.start_send(id).unwrap());
    assert!(!e.f.store.cancel_send(e.f.acct, id).unwrap());
    // The row is `sending`: a crash-restart puts it back and it goes once.
    e.f.store.requeue_sending(e.f.acct).unwrap();
    assert_eq!(run(&mut e, 200).await, 1);
    assert_eq!(e.smtp.sent().len(), 1);
}

#[tokio::test]
async fn permanent_error_fails_and_keeps_draft() {
    let mut e = env();
    let (draft, _, _) = queue(&mut e, 110);
    e.smtp
        .fail_next(SmtpError::Permanent("550 5.1.1 no such user".into()));
    assert_eq!(run(&mut e, 110).await, 0);
    assert!(events(&mut e.rx).contains(&CoreEvent::SendFailed {
        draft_id: draft.0,
        reason: "550 5.1.1 no such user".into(),
    }));
    assert_eq!(e.f.store.list_drafts(e.f.acct).unwrap().len(), 1);
    assert_eq!(run(&mut e, 10_000).await, 0, "a failed send is not retried");
    assert!(e.smtp.sent().is_empty());
}

#[tokio::test]
async fn transient_error_retries_with_backoff() {
    let mut e = env();
    queue(&mut e, 100);
    let mut now = 100;
    for wait in [30, 60, 300, 900, 900] {
        e.smtp
            .fail_next(SmtpError::Transient("421 try later".into()));
        assert_eq!(run(&mut e, now).await, 0);
        assert_eq!(run(&mut e, now + wait - 1).await, 0, "not before {wait} s");
        now += wait;
    }
    assert_eq!(run(&mut e, now).await, 1);
    assert_eq!(e.smtp.sent().len(), 1);
}

#[tokio::test]
async fn after_data_loss_does_not_resend_when_in_sent() {
    let mut e = env();
    let (draft, _, mid) = queue(&mut e, 100);
    e.smtp
        .fail_next(SmtpError::AfterData("connection reset".into()));
    assert_eq!(run(&mut e, 100).await, 0);
    assert_eq!(e.smtp.attempts(), 1);
    e.imap.set_search_result(&search_key(&mid), &[77]);
    assert_eq!(run(&mut e, 130).await, 1);
    assert_eq!(e.smtp.attempts(), 1, "no second SMTP send");
    assert!(e.f.store.get_draft(e.f.acct, draft).unwrap().is_none());
}

#[tokio::test]
async fn after_data_loss_resends_when_not_in_sent() {
    let mut e = env();
    queue(&mut e, 100);
    e.smtp.fail_next(SmtpError::AfterData("timeout".into()));
    assert_eq!(run(&mut e, 100).await, 0);
    assert_eq!(run(&mut e, 130).await, 1);
    assert_eq!(e.imap.search_raw_calls(), 1, "checked Sent first");
    assert_eq!(e.smtp.sent().len(), 1);
}

#[tokio::test]
async fn crash_in_sending_checks_sent_first() {
    let mut e = env();
    let (_, id, mid) = queue(&mut e, 100);
    assert!(e.f.store.start_send(id).unwrap());
    // Crash here, then restart:
    assert_eq!(e.f.store.requeue_sending(e.f.acct).unwrap(), 1);
    e.imap.set_search_result(&search_key(&mid), &[5]);
    assert_eq!(run(&mut e, 100).await, 1);
    assert_eq!(e.smtp.attempts(), 0, "already in Gmail: not sent again");
}

#[tokio::test]
async fn missing_blob_fails_that_row_only() {
    let mut e = env();
    let (bad, _, _) = queue(&mut e, 100);
    let (good, _, _) = queue(&mut e, 100);
    // Lose the first row's raw message.
    let conn = rusqlite::Connection::open(e.f.dir.path().join("mail.db")).unwrap();
    conn.execute(
        "UPDATE outbox SET raw_blob = ?1 WHERE draft_id = ?2",
        rusqlite::params!["0".repeat(64), bad.0],
    )
    .unwrap();
    assert_eq!(run(&mut e, 100).await, 1, "the other row still goes");
    let ev = events(&mut e.rx);
    assert!(ev.contains(&CoreEvent::Sent { draft_id: good.0 }));
    assert!(
        ev.iter()
            .any(|x| matches!(x, CoreEvent::SendFailed { draft_id, .. } if *draft_id == bad.0))
    );
    assert_eq!(run(&mut e, 10_000).await, 0, "the bad row is not retried");
}

#[tokio::test]
async fn transient_error_tells_the_user() {
    let mut e = env();
    let (draft, _, _) = queue(&mut e, 100);
    e.smtp
        .fail_next(SmtpError::Transient("421 try later".into()));
    run(&mut e, 100).await;
    assert!(events(&mut e.rx).contains(&CoreEvent::SendRetrying {
        draft_id: draft.0,
        reason: "421 try later".into(),
    }));
}

#[tokio::test]
async fn one_live_row_per_draft() {
    let mut e = env();
    let (draft, id, _) = queue(&mut e, 110);
    let d = e.f.store.get_draft(e.f.acct, draft).unwrap().unwrap();
    let built = build(&d, FROM, &e.blobs, 0).unwrap();
    let blob = e.blobs.put(&built.raw).unwrap();
    let acct = e.f.acct;
    let again =
        |s: &mut roligmail_core::store::Store| s.enqueue_send(acct, draft, 1, &built, &blob, 110);
    let queued = |r| matches!(r, Err(CoreError::Compose(ComposeError::AlreadyQueued)));
    assert!(queued(again(&mut e.f.store)), "scheduled");
    assert!(e.f.store.start_send(id).unwrap());
    assert!(queued(again(&mut e.f.store)), "sending");
    e.f.store.fail_send(id, "550").unwrap();
    let second = again(&mut e.f.store).unwrap();
    assert!(e.f.store.cancel_send(acct, second).unwrap());
    again(&mut e.f.store).unwrap();
    assert_eq!(run(&mut e, 110).await, 1);
    assert_eq!(e.smtp.sent().len(), 1);
    // Sent, so the draft is gone: a late second send must not go out.
    assert!(matches!(again(&mut e.f.store), Err(CoreError::NotFound)));
}

#[tokio::test]
async fn cancel_is_scoped_to_the_account() {
    let mut e = env();
    let (_, id, _) = queue(&mut e, 110);
    let other = e.f.store.ensure_account("other@example.com").unwrap();
    assert!(!e.f.store.cancel_send(other, id).unwrap());
    assert_eq!(run(&mut e, 110).await, 1, "still queued");
}

#[tokio::test]
async fn a_failed_send_is_unfinished_until_its_draft_goes_out_again() {
    let mut e = env();
    let (draft, id, _) = queue(&mut e, 110);
    let acct = e.f.acct;
    let sends = |e: &Env| -> Vec<_> {
        let rows = e.f.store.unfinished(acct).unwrap();
        assert!(rows.iter().all(|r| r.kind == "send"));
        rows.into_iter()
            .map(|r| (r.failed, r.attempts, r.error))
            .collect()
    };
    assert_eq!(sends(&e), [(false, 0, None)]);
    e.f.store.fail_send(id, "550 no").unwrap();
    let failed = (true, 1, Some("550 no".to_owned()));
    assert_eq!(sends(&e), std::slice::from_ref(&failed));

    let d = e.f.store.get_draft(acct, draft).unwrap().unwrap();
    let built = build(&d, FROM, &e.blobs, 0).unwrap();
    let blob = e.blobs.put(&built.raw).unwrap();
    let again = |e: &mut Env| {
        e.f.store
            .enqueue_send(acct, draft, 1, &built, &blob, 110)
            .unwrap()
    };
    let undone = again(&mut e);
    assert_eq!(sends(&e), [(false, 0, None)], "only the new try");
    assert!(e.f.store.cancel_send(acct, undone).unwrap());
    assert_eq!(sends(&e), std::slice::from_ref(&failed), "undone");
    again(&mut e);
    assert_eq!(run(&mut e, 110).await, 1);
    assert!(sends(&e).is_empty(), "sent");

    let (draft, id, _) = queue(&mut e, 110);
    e.f.store.fail_send(id, "550 no").unwrap();
    assert_eq!(sends(&e), [failed]);
    e.f.store.delete_draft(acct, draft, 1).unwrap();
    assert!(sends(&e).is_empty(), "discarded");
}
