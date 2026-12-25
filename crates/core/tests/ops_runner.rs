mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::CoreError;
use roligmail_core::events::{CoreEvent, EventBus};
use roligmail_core::gmail::{ImapOps, SpecialUse};
use roligmail_core::ops::drain;
use roligmail_core::store::{Action, Flags, FolderState, MessageMeta, OpKind, Prior, Scope};
use roligmail_core::sync::incremental;
use roligmail_core::testing::FakeImap;

const INBOX: &str = "\\Inbox";

/// Store and fake server agree: `msgs` (msgid, thrid) sit in All Mail
/// with `\Inbox`, UID = msgid. Folder states carry UIDVALIDITY 1.
async fn setup(msgs: &[(u64, u64)]) -> (Fixture, FakeImap, EventBus) {
    let mut f = fixture();
    let mut imap = FakeImap::new();
    let metas: Vec<MessageMeta> = msgs
        .iter()
        .map(|(id, t)| meta(*id, *t, *id as i64, Flags::empty(), &[INBOX]))
        .collect();
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    for m in metas {
        imap.add(m);
    }
    let all = f.all_mail;
    trust(&mut f, all);
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    trust(&mut f, trash);
    (f, imap, EventBus::new())
}

fn trust(f: &mut Fixture, folder: i64) {
    let st = FolderState {
        uidvalidity: 1,
        ..Default::default()
    };
    f.store.save_folder_state(folder, &st).unwrap();
}

fn trash_id(f: &Fixture) -> i64 {
    f.store.folder_id(f.acct, "\\Trash").unwrap().unwrap()
}

async fn server_msgs(imap: &mut FakeImap, folder: SpecialUse) -> Vec<MessageMeta> {
    imap.select(folder).await.unwrap();
    imap.fetch_meta(1..=u32::MAX).await.unwrap()
}

async fn server_labels(imap: &mut FakeImap, folder: SpecialUse, msgid: u64) -> Vec<String> {
    server_msgs(imap, folder)
        .await
        .into_iter()
        .find(|m| m.gm_msgid == msgid)
        .unwrap_or_else(|| panic!("msg {msgid} not in {folder:?}"))
        .labels
}

fn local_labels(f: &Fixture, thrid: u64, msgid: u64) -> Vec<String> {
    f.store
        .thread_messages(f.acct, thrid)
        .unwrap()
        .into_iter()
        .find(|m| m.gm_msgid == msgid)
        .unwrap()
        .labels
}

#[tokio::test]
async fn archive_runs_store_labels() {
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 7)]).await;
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    assert_eq!(f.store.op_state(a.ops[0]).unwrap(), None);
    for id in [1, 2] {
        assert!(
            !server_labels(&mut imap, SpecialUse::All, id)
                .await
                .contains(&INBOX.to_string())
        );
    }
    assert_eq!(
        imap.write_calls(),
        vec!["STORE_LABELS All -1,2 [\"\\\\Inbox\"]"]
    );
}

#[tokio::test]
async fn mark_read_sets_seen() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::MarkRead)
        .unwrap();
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    let m = server_msgs(&mut imap, SpecialUse::All).await;
    assert!(m[0].flags.contains(Flags::SEEN));
}

#[tokio::test]
async fn trash_moves_and_records_copyuid() {
    let (mut f, mut imap, bus) = setup(&[(5, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Trash)
        .unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 5).unwrap(),
        Some((trash_id(&f), 0))
    );
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
    assert_eq!(
        f.store.message_location(f.acct, 5).unwrap(),
        Some((trash_id(&f), 1))
    );
    assert!(server_labels(&mut imap, SpecialUse::Trash, 5).await.len() <= 1);
    assert!(server_msgs(&mut imap, SpecialUse::All).await.is_empty());
}

#[tokio::test]
async fn restore_moves_to_all_and_adds_inbox() {
    let (mut f, mut imap, bus) = setup(&[(5, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Trash)
        .unwrap();
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    f.store
        .apply_action(f.acct, 7, Scope::Trash, Action::Restore)
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
    let m = server_msgs(&mut imap, SpecialUse::All).await;
    assert_eq!(m.len(), 1);
    assert!(m[0].labels.contains(&INBOX.to_string()));
    assert!(server_msgs(&mut imap, SpecialUse::Trash).await.is_empty());
    assert_eq!(
        f.store.message_location(f.acct, 5).unwrap(),
        Some((f.all_mail, m[0].uid))
    );
}

#[tokio::test]
async fn delete_forever_expunges_in_trash() {
    let (mut f, mut imap, bus) = setup(&[(5, 7), (6, 8)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Trash)
        .unwrap();
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    f.store
        .apply_action(f.acct, 7, Scope::Trash, Action::DeleteForever)
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
    assert!(server_msgs(&mut imap, SpecialUse::Trash).await.is_empty());
    assert_eq!(server_msgs(&mut imap, SpecialUse::All).await.len(), 1);
    assert!(imap.write_calls().contains(&"EXPUNGE Trash 1".to_string()));
}

#[tokio::test]
async fn expunge_never_runs_in_all_mail() {
    let (mut f, mut imap, bus) = setup(&[(5, 7)]).await;
    let prior = Prior {
        gm_msgid: 5,
        folder: f.all_mail,
        uid: 5,
        uidvalidity: 1,
        flags: Flags::empty(),
        labels: vec![INBOX.into()],
    };
    let id = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::DeleteForever, 7, &[prior])
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.failed, 1);
    assert_eq!(f.store.op_state(id).unwrap().as_deref(), Some("failed"));
    assert!(imap.write_calls().is_empty());
    assert_eq!(server_msgs(&mut imap, SpecialUse::All).await.len(), 1);
}

#[tokio::test]
async fn stale_uid_resolves_by_msgid() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.renumber(100, 2);
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    let m = server_msgs(&mut imap, SpecialUse::All).await;
    assert_eq!(m[0].uid, 101);
    assert!(!m[0].labels.contains(&INBOX.to_string()));
}

#[tokio::test]
async fn changed_uidvalidity_never_trusts_uid() {
    // Server UID 1 is now message 2; message 1 sits at UID 2.
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 8)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    let mut a = meta(1, 7, 1, Flags::empty(), &[INBOX]);
    a.uid = 2;
    let mut b = meta(2, 8, 2, Flags::empty(), &[INBOX]);
    b.uid = 1;
    let mut server = FakeImap::new();
    server.add(a);
    server.add(b);
    server.set_uidvalidity(9);
    let r = drain(&mut server, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
    assert!(
        server_labels(&mut server, SpecialUse::All, 2)
            .await
            .contains(&INBOX.to_string())
    );
    assert!(
        !server_labels(&mut server, SpecialUse::All, 1)
            .await
            .contains(&INBOX.to_string())
    );
    let _ = &mut imap;
}

#[tokio::test]
async fn missing_message_fails_only_that_message() {
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 7)]).await;
    let mut rx = bus.subscribe();
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.expunge(2);
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 1));
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("failed")
    );
    assert!(
        !server_labels(&mut imap, SpecialUse::All, 1)
            .await
            .contains(&INBOX.to_string())
    );
    assert!(!local_labels(&f, 7, 1).contains(&INBOX.to_string()));
    assert!(local_labels(&f, 7, 2).contains(&INBOX.to_string()));
    let mut failed = 0;
    while let Ok(e) = rx.try_recv() {
        if let CoreEvent::OpFailed {
            thrid,
            kind,
            subject,
        } = e
        {
            assert_eq!(
                (thrid, kind.as_str(), subject.as_str()),
                (7, "archive", "Subject 1")
            );
            failed += 1;
        }
    }
    assert_eq!(failed, 1);
}

#[tokio::test]
async fn already_moved_counts_as_done() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Trash)
        .unwrap();
    imap.move_to(1, SpecialUse::Trash);
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((trash_id(&f), 1))
    );
}

#[tokio::test]
async fn transient_error_retries_later() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.fail_command("STORE_LABELS", CoreError::Throttled);
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 1000)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 0));
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("queued")
    );
    assert!(f.store.due_ops(f.acct, 1001).unwrap().is_empty());
    let due = f.store.due_ops(f.acct, 1002).unwrap();
    assert_eq!(due[0].attempts, 1);
    // The local change stays: the op will run again.
    assert!(!local_labels(&f, 7, 1).contains(&INBOX.to_string()));
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 1002)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
}

#[tokio::test]
async fn dropped_connection_requeues_and_asks_for_reconnect() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.fail_command("STORE_LABELS", CoreError::Imap("closed".into()));
    let e = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap_err();
    assert!(matches!(e, CoreError::Imap(_)));
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("queued")
    );
}

#[tokio::test]
async fn permanent_no_reverts_and_emits() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let mut rx = bus.subscribe();
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.fail_command("STORE_LABELS", CoreError::Rejected("no".into()));
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 1));
    assert_eq!(r.threads, vec![7]);
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("failed")
    );
    assert!(local_labels(&f, 7, 1).contains(&INBOX.to_string()));
    let mut n = 0;
    while let Ok(e) = rx.try_recv() {
        if matches!(e, CoreEvent::OpFailed { .. }) {
            n += 1;
        }
    }
    assert_eq!(n, 1);
}

#[tokio::test]
async fn corrupt_payload_fails_only_that_op() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let bad = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 9, &[])
        .unwrap();
    let conn = rusqlite::Connection::open(f.dir.path().join("mail.db")).unwrap();
    conn.execute("UPDATE ops SET payload = 'not json' WHERE id = ?1", [bad])
        .unwrap();
    let good = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 1));
    assert_eq!(f.store.op_state(bad).unwrap().as_deref(), Some("failed"));
    assert_eq!(f.store.op_state(good.ops[0]).unwrap(), None);
}

#[tokio::test]
async fn undone_op_is_skipped() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 0));
    assert!(imap.write_calls().is_empty());
}

#[tokio::test]
async fn transient_no_codes_retry() {
    // Session maps NO [UNAVAILABLE] and friends to Throttled (unit-tested
    // there); the runner must queue again, revert nothing, emit nothing.
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let mut rx = bus.subscribe();
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.fail_command("STORE_LABELS", CoreError::Throttled);
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 50)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 0));
    assert!(r.threads.is_empty());
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("queued")
    );
    assert_eq!(f.store.due_ops(f.acct, 52).unwrap()[0].attempts, 1);
    assert!(!local_labels(&f, 7, 1).contains(&INBOX.to_string()));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn undo_archive_keeps_non_inbox_out() {
    // Msg 1 sits in the Inbox; msg 2 is a sent reply without \Inbox.
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    let sent = meta(2, 7, 2, Flags::SEEN, &[]);
    f.store
        .upsert_messages(f.acct, f.all_mail, std::slice::from_ref(&sent))
        .unwrap();
    imap.add(sent);
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(u.ops.len(), 1);
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    let inbox = INBOX.to_string();
    assert!(
        server_labels(&mut imap, SpecialUse::All, 1)
            .await
            .contains(&inbox)
    );
    assert!(
        !server_labels(&mut imap, SpecialUse::All, 2)
            .await
            .contains(&inbox)
    );
}

/// Puts `msgs` (msgid, thrid) in Trash, locally and on the server, at
/// UIDs 1, 2, ... in order.
fn in_trash(f: &mut Fixture, imap: &mut FakeImap, msgs: &[(u64, u64)]) {
    let trash = trash_id(f);
    for (i, (id, t)) in msgs.iter().enumerate() {
        let mut m = meta(*id, *t, *id as i64, Flags::SEEN, &[]);
        m.uid = i as u32 + 1;
        f.store
            .upsert_messages(f.acct, trash, std::slice::from_ref(&m))
            .unwrap();
        imap.add_to(SpecialUse::Trash, m);
    }
}

#[tokio::test]
async fn uidvalidity_reset_between_enqueue_and_drain_resolves_by_msgid() {
    // Archive is queued for msg 1 at UID 1. Gmail then renumbers All Mail
    // (msg 2 now has UID 1) and a sync takes the new UIDVALIDITY before
    // the op runs: the queued UID 1 must not be used.
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 8)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.renumber_in(SpecialUse::All, 9, |uid| 3 - uid);
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    let inbox = INBOX.to_string();
    assert!(
        !server_labels(&mut imap, SpecialUse::All, 1)
            .await
            .contains(&inbox)
    );
    assert!(
        server_labels(&mut imap, SpecialUse::All, 2)
            .await
            .contains(&inbox)
    );
    // The UID found by message id is recorded.
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 2))
    );
}

#[tokio::test]
async fn uidvalidity_reset_between_enqueue_and_drain_delete_forever() {
    let (mut f, mut imap, bus) = setup(&[]).await;
    in_trash(&mut f, &mut imap, &[(5, 7), (6, 8)]);
    f.store
        .apply_action(f.acct, 7, Scope::Trash, Action::DeleteForever)
        .unwrap();
    imap.renumber_in(SpecialUse::Trash, 9, |uid| 3 - uid);
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    let left: Vec<u64> = server_msgs(&mut imap, SpecialUse::Trash)
        .await
        .iter()
        .map(|m| m.gm_msgid)
        .collect();
    assert_eq!(left, vec![6]);
}

#[tokio::test]
async fn prior_without_uidvalidity_is_never_trusted() {
    // A payload queued before priors carried UIDVALIDITY reads as 0.
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 8)]).await;
    let prior = Prior {
        gm_msgid: 1,
        folder: f.all_mail,
        uid: 2,
        uidvalidity: 0,
        flags: Flags::empty(),
        labels: vec![INBOX.into()],
    };
    f.store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 7, &[prior])
        .unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!(r.done, 1);
    let inbox = INBOX.to_string();
    assert!(
        !server_labels(&mut imap, SpecialUse::All, 1)
            .await
            .contains(&inbox)
    );
    assert!(
        server_labels(&mut imap, SpecialUse::All, 2)
            .await
            .contains(&inbox)
    );
}

#[tokio::test]
async fn failed_delete_forever_restores_row() {
    let (mut f, mut imap, bus) = setup(&[]).await;
    in_trash(&mut f, &mut imap, &[(5, 7)]);
    f.store
        .apply_action(f.acct, 7, Scope::Trash, Action::DeleteForever)
        .unwrap();
    assert_eq!(f.store.message_location(f.acct, 5).unwrap(), None);
    imap.fail_command("EXPUNGE", CoreError::Rejected("no".into()));
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 1));
    assert_eq!(r.threads, vec![7]);
    assert_eq!(
        f.store.message_location(f.acct, 5).unwrap(),
        Some((trash_id(&f), 1))
    );
    assert_eq!(f.store.thread_messages(f.acct, 7).unwrap().len(), 1);
}

#[tokio::test]
async fn failed_delete_forever_restores_row_after_reconnect() {
    // The connection drops while the rows are fetched back: no sync pass
    // would ever bring them in again, so the op has to stay queued.
    let (mut f, mut imap, bus) = setup(&[]).await;
    in_trash(&mut f, &mut imap, &[(5, 7)]);
    let mut rx = bus.subscribe();
    f.store
        .apply_action(f.acct, 7, Scope::Trash, Action::DeleteForever)
        .unwrap();
    let failures = |rx: &mut tokio::sync::broadcast::Receiver<CoreEvent>| {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|e| matches!(e, CoreEvent::OpFailed { .. }))
            .count()
    };
    imap.fail_command("EXPUNGE", CoreError::Rejected("no".into()));
    imap.fail_command("SEARCH_MSGID", CoreError::Imap("connection lost".into()));
    assert!(
        drain(&mut imap, &mut f.store, f.acct, &bus, 0)
            .await
            .is_err()
    );
    assert_eq!(f.store.op_counts(f.acct).unwrap(), (1, 0));
    assert_eq!(failures(&mut rx), 0);

    imap.fail_command("EXPUNGE", CoreError::Rejected("no".into()));
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 1_000)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 1));
    assert_eq!(failures(&mut rx), 1);
    assert_eq!(
        f.store.message_location(f.acct, 5).unwrap(),
        Some((trash_id(&f), 1))
    );
}

/// Someone adds a label in Gmail web while the op waits in the queue. Sync
/// does not touch a row with a pending op, so the change reaches the store
/// only if the runner reads the message back when the op ends.
async fn label_added_in_gmail_while_pending(fail: bool) -> (Fixture, Vec<String>) {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    f.store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    imap.set_labels(1, &[INBOX, "Work"]);
    if fail {
        imap.fail_command("STORE_LABELS", CoreError::Rejected("no".into()));
    }
    drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    let server = if fail {
        vec![INBOX.to_string(), "Work".to_string()]
    } else {
        server_labels(&mut imap, SpecialUse::All, 1).await
    };
    (f, server)
}

#[tokio::test]
async fn done_op_reads_back_changes_made_in_gmail_meanwhile() {
    // Gmail may not bump MODSEQ for a STORE that changes nothing, so the
    // next shallow pass cannot be trusted to bring the label in.
    let (f, server) = label_added_in_gmail_while_pending(false).await;
    let mut local = local_labels(&f, 7, 1);
    local.sort();
    let mut server = server;
    server.sort();
    assert_eq!(local, server);
    assert!(local.contains(&"Work".to_string()));
}

#[tokio::test]
async fn failed_op_reads_back_changes_made_in_gmail_meanwhile() {
    // The revert puts back the labels from before the action, which lack
    // the one added in Gmail.
    let (f, _) = label_added_in_gmail_while_pending(true).await;
    let local = local_labels(&f, 7, 1);
    assert!(local.contains(&"Work".to_string()), "{local:?}");
    assert!(local.contains(&INBOX.to_string()), "{local:?}");
}

#[tokio::test]
async fn star_and_unstar_reach_gmail() {
    let (mut f, mut imap, bus) = setup(&[(1, 7), (2, 7)]).await;
    for (action, on) in [(Action::Star, true), (Action::Unstar, false)] {
        f.store
            .apply_action(f.acct, 7, Scope::Mail, action)
            .unwrap();
        let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
            .await
            .unwrap();
        assert_eq!((r.done, r.failed), (1, 0));
        let starred: Vec<_> = server_msgs(&mut imap, SpecialUse::All)
            .await
            .iter()
            .map(|m| (m.gm_msgid, m.flags.contains(Flags::FLAGGED)))
            .collect();
        assert_eq!(starred, [(1, false), (2, on)]);
    }
    assert_eq!(
        imap.write_calls(),
        [
            "STORE_FLAGS All +2 Flags(FLAGGED)",
            "STORE_FLAGS All -2 Flags(FLAGGED)"
        ]
    );
}

#[tokio::test]
async fn a_star_gmail_refuses_goes_off_again() {
    let (mut f, mut imap, bus) = setup(&[(1, 7)]).await;
    imap.expunge(1);
    f.store.apply_star(f.acct, 1, true).unwrap();
    let r = drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (0, 1));
    let m = &f.store.thread_messages(f.acct, 7).unwrap()[0];
    assert!(!m.flags.contains(Flags::FLAGGED) && m.labels == [INBOX]);
}
