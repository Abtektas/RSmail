mod common;

use common::fixture;
use rsmail_core::store::{Flags, OpKind, Prior, Store};

fn prior(msgid: u64, folder: i64) -> Prior {
    Prior {
        gm_msgid: msgid,
        folder,
        uid: msgid as u32,
        flags: Flags::SEEN | Flags::FLAGGED,
        labels: vec!["\\Inbox".into()],
    }
}

#[test]
fn enqueue_then_due_in_id_order() {
    let mut f = fixture();
    let a = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 7, &[prior(1, f.all_mail)])
        .unwrap();
    let b = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::SetSeen(false), 8, &[prior(2, f.all_mail)])
        .unwrap();
    let due = f.store.due_ops(f.acct, 0).unwrap();
    assert_eq!(due.iter().map(|o| o.id).collect::<Vec<_>>(), [a, b]);
    assert_eq!(due[0].kind, OpKind::Archive);
    assert_eq!(due[0].thrid, 7);
    assert_eq!(due[0].messages, vec![prior(1, f.all_mail)]);
    assert_eq!(due[0].attempts, 0);
    assert_eq!(due[1].kind, OpKind::SetSeen(false));
}

#[test]
fn kinds_round_trip() {
    let mut f = fixture();
    let kinds = [
        OpKind::Archive,
        OpKind::Unarchive,
        OpKind::Trash,
        OpKind::Restore,
        OpKind::Spam,
        OpKind::NotSpam,
        OpKind::DeleteForever,
        OpKind::SetSeen(true),
        OpKind::SetSeen(false),
    ];
    for k in kinds {
        f.store.enqueue_op_for_test(f.acct, k, 1, &[]).unwrap();
    }
    let got: Vec<_> = f
        .store
        .due_ops(f.acct, 0)
        .unwrap()
        .into_iter()
        .map(|o| o.kind)
        .collect();
    assert_eq!(got, kinds);
}

#[test]
fn retry_delays_until_next_attempt() {
    let mut f = fixture();
    let id = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Trash, 1, &[prior(1, f.all_mail)])
        .unwrap();
    f.store.start_op(id).unwrap();
    assert!(f.store.due_ops(f.acct, 100).unwrap().is_empty());
    f.store.retry_op(id, "timeout", 150).unwrap();
    assert!(f.store.due_ops(f.acct, 149).unwrap().is_empty());
    let due = f.store.due_ops(f.acct, 150).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].attempts, 1);
    assert_eq!(f.store.op_state(id).unwrap().as_deref(), Some("queued"));
}

#[test]
fn finish_deletes_row() {
    let mut f = fixture();
    let id = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Spam, 1, &[prior(1, f.all_mail)])
        .unwrap();
    f.store.start_op(id).unwrap();
    f.store.finish_op(id).unwrap();
    assert_eq!(f.store.op_state(id).unwrap(), None);
    assert_eq!(f.store.op_counts(f.acct).unwrap(), (0, 0));
}

#[test]
fn queue_survives_reopen_and_requeues_running() {
    let mut f = fixture();
    let a = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 1, &[prior(1, f.all_mail)])
        .unwrap();
    let b = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Trash, 2, &[prior(2, f.all_mail)])
        .unwrap();
    f.store.start_op(a).unwrap();
    drop(f.store);
    let mut store = Store::open(&f.dir.path().join("mail.db")).unwrap();
    assert_eq!(store.due_ops(f.acct, 0).unwrap().len(), 1);
    assert_eq!(store.requeue_running(f.acct).unwrap(), 1);
    let ids: Vec<_> = store
        .due_ops(f.acct, 0)
        .unwrap()
        .iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(ids, [a, b]);
}

#[test]
fn pending_msgids_covers_queued_and_running_not_failed() {
    let mut f = fixture();
    let queued = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 1, &[prior(10, f.all_mail)])
        .unwrap();
    let running = f
        .store
        .enqueue_op_for_test(
            f.acct,
            OpKind::Trash,
            2,
            &[prior(20, f.all_mail), prior(21, f.all_mail)],
        )
        .unwrap();
    let failed = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Spam, 3, &[prior(30, f.all_mail)])
        .unwrap();
    f.store.start_op(running).unwrap();
    f.store.fail_op_row(failed, "gone").unwrap();
    let ids = f.store.pending_msgids(f.acct).unwrap();
    assert_eq!(ids, [10, 20, 21].into_iter().collect());
    assert_eq!(f.store.op_counts(f.acct).unwrap(), (2, 1));
    assert_eq!(f.store.op_state(queued).unwrap().as_deref(), Some("queued"));
    assert_eq!(f.store.op_state(failed).unwrap().as_deref(), Some("failed"));
}

#[test]
fn prune_failed_keeps_recent() {
    let mut f = fixture();
    let old = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 1, &[])
        .unwrap();
    let recent = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 2, &[])
        .unwrap();
    let live = f
        .store
        .enqueue_op_for_test(f.acct, OpKind::Archive, 3, &[])
        .unwrap();
    f.store.fail_op_row(old, "x").unwrap();
    f.store.fail_op_row(recent, "x").unwrap();
    let conn = rusqlite::Connection::open(f.dir.path().join("mail.db")).unwrap();
    conn.execute("UPDATE ops SET created_at = 1000 WHERE id = ?1", [old])
        .unwrap();
    conn.execute("UPDATE ops SET created_at = 5000 WHERE id = ?1", [recent])
        .unwrap();
    conn.execute("UPDATE ops SET created_at = 1000 WHERE id = ?1", [live])
        .unwrap();
    f.store.prune_failed(f.acct, 2000).unwrap();
    assert_eq!(f.store.op_state(old).unwrap(), None);
    assert_eq!(f.store.op_state(recent).unwrap().as_deref(), Some("failed"));
    assert_eq!(f.store.op_state(live).unwrap().as_deref(), Some("queued"));
}
