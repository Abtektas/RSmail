mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::CoreError;
use roligmail_core::store::{
    Action, Category, Flags, FolderState, OpKind, Prior, Scope, Store, ThreadCursor, Unfinished,
    View,
};

fn prior(msgid: u64, folder: i64) -> Prior {
    Prior {
        gm_msgid: msgid,
        folder,
        uid: msgid as u32,
        uidvalidity: 0,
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
        OpKind::SetStarred(true),
        OpKind::SetStarred(false),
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
fn unfinished_lists_failed_actions_first_then_the_newest() {
    let mut f = fixture();
    let mut add = |kind| f.store.enqueue_op_for_test(f.acct, kind, 1, &[]).unwrap();
    let failed = add(OpKind::Archive);
    let retried = add(OpKind::SetSeen(true));
    let done = add(OpKind::Spam);
    let running = add(OpKind::Trash);
    let conn = rusqlite::Connection::open(f.dir.path().join("mail.db")).unwrap();
    for (id, at) in [(failed, 1000), (retried, 2000), (running, 3000)] {
        conn.execute("UPDATE ops SET created_at = ?2 WHERE id = ?1", [id, at])
            .unwrap();
    }
    f.store.retry_op(failed, "timeout", 0).unwrap();
    f.store.fail_op_row(failed, "NO <b>refused</b>").unwrap();
    f.store.retry_op(retried, "timeout", 0).unwrap();
    f.store.finish_op(done).unwrap();
    f.store.start_op(running).unwrap();
    let row = |kind: &str, failed, created_at, attempts, error: Option<&str>| Unfinished {
        kind: kind.into(),
        failed,
        created_at,
        attempts,
        error: error.map(Into::into),
    };
    assert_eq!(
        f.store.unfinished(f.acct).unwrap(),
        [
            row("archive", true, 1000, 2, Some("NO <b>refused</b>")),
            row("trash", false, 3000, 0, None),
            row("seen", false, 2000, 1, Some("timeout")),
        ]
    );
    let other = f.store.ensure_account("other@example.com").unwrap();
    assert!(f.store.unfinished(other).unwrap().is_empty());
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

const INBOX: &str = "\\Inbox";

fn flags_labels(f: &common::Fixture, msgid: u64, thrid: u64) -> (Flags, Vec<String>) {
    let m = f
        .store
        .thread_messages(f.acct, thrid)
        .unwrap()
        .into_iter()
        .find(|m| m.gm_msgid == msgid)
        .unwrap();
    (m.flags, m.labels)
}

fn msgids(op: &roligmail_core::store::Op) -> Vec<u64> {
    op.messages.iter().map(|p| p.gm_msgid).collect()
}

#[test]
fn archive_removes_inbox_and_queues_op() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX, "\\Sent"])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    assert_eq!(a.threads, [10]);
    assert_eq!(a.ops.len(), 1);
    assert_eq!(flags_labels(&f, 1, 10).1, ["\\Sent"]);
    let due = f.store.due_ops(f.acct, 0).unwrap();
    assert_eq!(due[0].kind, OpKind::Archive);
    assert_eq!(due[0].messages.len(), 1);
    assert_eq!(due[0].messages[0].labels.len(), 2);
}

#[test]
fn trash_moves_row_with_unknown_uid() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((trash, 0))
    );
}

#[test]
fn trash_and_spam_leave_the_inbox_view_and_undo_brings_back() {
    // Gmail drops \Inbox on a move to Trash or Spam (live, 2026-12-12), and
    // the Inbox view lists by label: the thread must leave it at once.
    for action in [Action::Trash, Action::Spam] {
        let mut f = fixture();
        f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
        f.store.ensure_special_folder(f.acct, "\\Junk").unwrap();
        f.store
            .upsert_messages(
                f.acct,
                f.all_mail,
                &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
            )
            .unwrap();
        let inbox = |s: &Store| {
            s.list_threads(f.acct, View::Inbox(Category::Primary), None, 50)
                .unwrap()
                .len()
        };
        assert_eq!(inbox(&f.store), 1);
        let applied = f
            .store
            .apply_action(f.acct, 10, Scope::Mail, action)
            .unwrap();
        assert_eq!(inbox(&f.store), 0, "{action:?} leaves the Inbox view");
        f.store.undo(f.acct, &applied.ops).unwrap();
        assert_eq!(inbox(&f.store), 1, "undo of {action:?} brings it back");
    }
}

#[test]
fn scope_limits_messages() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .upsert_messages(f.acct, trash, &[meta(2, 10, 101, Flags::SEEN, &[])])
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    assert_eq!(msgids(&f.store.due_ops(f.acct, 0).unwrap()[0]), [1]);
    f.store
        .apply_action(f.acct, 10, Scope::Trash, Action::DeleteForever)
        .unwrap();
    assert_eq!(f.store.message_location(f.acct, 2).unwrap(), None);
    assert!(f.store.message_location(f.acct, 1).unwrap().is_some());
}

#[test]
fn delete_forever_refused_in_mail_scope() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let err = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::DeleteForever)
        .unwrap_err();
    assert!(matches!(err, CoreError::Refused(_)));
    assert!(f.store.message_location(f.acct, 1).unwrap().is_some());
    assert!(f.store.due_ops(f.acct, 0).unwrap().is_empty());
}

#[test]
fn later_mail_not_touched() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(2, 10, 200, Flags::empty(), &[INBOX])],
        )
        .unwrap();
    assert_eq!(flags_labels(&f, 2, 10).1, [INBOX]);
    assert_eq!(msgids(&f.store.due_ops(f.acct, 0).unwrap()[0]), [1]);
}

#[test]
fn mark_read_only_unread() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[
                meta(1, 10, 100, Flags::SEEN, &[INBOX]),
                meta(2, 10, 101, Flags::empty(), &[INBOX]),
            ],
        )
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::MarkRead)
        .unwrap();
    assert!(flags_labels(&f, 2, 10).0.contains(Flags::SEEN));
    let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
    assert_eq!(op.kind, OpKind::SetSeen(true));
    assert_eq!(msgids(op), [2]);
    let again = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::MarkRead)
        .unwrap();
    assert!(again.ops.is_empty() && again.threads.is_empty());
    assert_eq!(f.store.due_ops(f.acct, 0).unwrap().len(), 1);
}

#[test]
fn mark_read_all_spans_folders() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::empty(), &[INBOX])],
        )
        .unwrap();
    f.store
        .upsert_messages(f.acct, trash, &[meta(2, 10, 101, Flags::empty(), &[])])
        .unwrap();
    let a = f.store.apply_mark_read_all(f.acct, 10).unwrap();
    assert_eq!(a.ops.len(), 1);
    assert!(flags_labels(&f, 1, 10).0.contains(Flags::SEEN));
    assert!(flags_labels(&f, 2, 10).0.contains(Flags::SEEN));
    assert_eq!(f.store.due_ops(f.acct, 0).unwrap()[0].messages.len(), 2);
    let again = f.store.apply_mark_read_all(f.acct, 10).unwrap();
    assert!(again.ops.is_empty());
}

#[test]
fn undo_queued_drops_op_and_restores() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert!(u.ops.is_empty());
    assert_eq!(u.threads, [10]);
    assert_eq!(f.store.op_state(a.ops[0]).unwrap(), None);
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 1))
    );
    assert_eq!(flags_labels(&f, 1, 10).1, [INBOX]);
}

#[test]
fn undo_done_queues_inverse() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    f.store.start_op(a.ops[0]).unwrap();
    f.store.finish_op(a.ops[0]).unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(u.ops.len(), 1);
    assert_eq!(flags_labels(&f, 1, 10).1, [INBOX]);
    let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
    assert_eq!(op.kind, OpKind::Unarchive);
    assert_eq!(msgids(op), [1]);
}

#[test]
fn undo_running_trash_queues_restore() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    f.store.start_op(a.ops[0]).unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(u.ops.len(), 1);
    assert_ne!(u.ops[0], a.ops[0]);
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 0))
    );
    assert_eq!(f.store.due_ops(f.acct, 0).unwrap()[0].kind, OpKind::Restore);
}

#[test]
fn undo_after_failure_is_noop() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    f.store.fail_op_row(a.ops[0], "gone").unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert!(u.ops.is_empty());
    assert_eq!(
        f.store.op_state(a.ops[0]).unwrap().as_deref(),
        Some("failed")
    );
    assert!(flags_labels(&f, 1, 10).1.is_empty());
}

#[test]
fn unknown_uid_never_fetched() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    assert!(f.store.bodies_to_fetch(trash, 10).unwrap().is_empty());
}

#[test]
fn set_uid_records_real_uid() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    f.store.set_uid(f.acct, 1, trash, 42).unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((trash, 42))
    );
}

#[test]
fn set_uid_ignores_row_in_other_folder() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    f.store.start_op(a.ops[0]).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    assert!(!f.store.set_uid(f.acct, 1, trash, 42).unwrap());
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 0))
    );
}

#[test]
fn undo_done_trash_of_archived_stays_archived() {
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 10, 100, Flags::SEEN, &[])])
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Trash)
        .unwrap();
    f.store.start_op(a.ops[0]).unwrap();
    f.store.finish_op(a.ops[0]).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 0))
    );
    assert!(flags_labels(&f, 1, 10).1.is_empty());
    let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
    assert_eq!(op.kind, OpKind::Restore);
    assert!(op.exact);
}

#[test]
fn undo_done_archive_skips_messages_without_inbox() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[
                meta(1, 10, 100, Flags::SEEN, &[INBOX]),
                meta(2, 10, 101, Flags::SEEN, &["\\Sent"]),
            ],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    assert!(!f.store.due_ops(f.acct, 0).unwrap()[0].exact);
    f.store.start_op(a.ops[0]).unwrap();
    f.store.finish_op(a.ops[0]).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(flags_labels(&f, 1, 10).1, [INBOX]);
    assert_eq!(flags_labels(&f, 2, 10).1, ["\\Sent"]);
}

#[test]
fn start_op_false_after_undo_drops_it() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    let due = f.store.due_ops(f.acct, 0).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    assert!(!f.store.start_op(due[0].id).unwrap());
    assert_eq!(f.store.op_state(due[0].id).unwrap(), None);
}

#[test]
fn undo_after_finish_on_other_store() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    let mut other = Store::open(&f.dir.path().join("mail.db")).unwrap();
    assert!(other.start_op(a.ops[0]).unwrap());
    other.finish_op(a.ops[0]).unwrap();
    let u = f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(u.ops.len(), 1);
    assert_eq!(
        f.store.due_ops(f.acct, 0).unwrap()[0].kind,
        OpKind::Unarchive
    );
}

#[test]
fn exact_op_payload_carries_targets() {
    let mut f = fixture();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[
                meta(1, 10, 100, Flags::SEEN, &[INBOX]),
                meta(2, 10, 101, Flags::SEEN, &["\\Sent"]),
            ],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    f.store.start_op(a.ops[0]).unwrap();
    f.store.finish_op(a.ops[0]).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
    assert_eq!(op.kind, OpKind::Unarchive);
    assert!(op.exact);
    assert_eq!(msgids(op), [1, 2]);
    assert!(
        op.messages
            .iter()
            .all(|p| !p.labels.contains(&INBOX.to_string()))
    );
    let t: Vec<_> = op
        .targets
        .iter()
        .map(|p| (p.gm_msgid, p.labels.contains(&INBOX.to_string())))
        .collect();
    assert_eq!(t, [(1, true), (2, false)]);
    let plain = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::MarkUnread)
        .unwrap();
    assert!(!plain.ops.is_empty());
    let last = f.store.due_ops(f.acct, 0).unwrap().pop().unwrap();
    assert!(last.targets.is_empty());
}

#[test]
fn undo_queued_after_uidvalidity_change_clears_uid() {
    // A sync took a new UIDVALIDITY while the op waited: the queued UID
    // belongs to the old numbering and must not come back.
    let mut f = fixture();
    let mut st = FolderState {
        uidvalidity: 1,
        ..Default::default()
    };
    f.store.save_folder_state(f.all_mail, &st).unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    let a = f
        .store
        .apply_action(f.acct, 10, Scope::Mail, Action::Archive)
        .unwrap();
    st.uidvalidity = 9;
    f.store.save_folder_state(f.all_mail, &st).unwrap();
    f.store.undo(f.acct, &a.ops).unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 0))
    );
    assert_eq!(flags_labels(&f, 1, 10).1, [INBOX]);
}

#[test]
fn write_transaction_waits_for_other_connection() {
    // Read in one connection, commit in another, then write in the first:
    // a deferred transaction fails with SQLITE_BUSY_SNAPSHOT here.
    let mut f = fixture();
    let mut other = Store::open(&f.dir.path().join("mail.db")).unwrap();
    let mut writer = None;
    f.store
        .write_after_read_for_test(|| {
            writer = Some(std::thread::spawn(move || other.kv_set("race", "second")));
            std::thread::sleep(std::time::Duration::from_millis(300));
        })
        .unwrap();
    writer.unwrap().join().unwrap().unwrap();
    assert_eq!(f.store.kv_get("race").unwrap().as_deref(), Some("second"));
}

#[test]
fn undo_after_other_ops_finished_undoes_its_own_op() {
    // Finished ops leave the table; their ids must not be handed out again,
    // or an Undo reaches another conversation.
    let mut f = fixture();
    let metas = [
        meta(1, 7, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 8, 200, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let mut ids = Vec::new();
    for thrid in [7, 8] {
        let a = f
            .store
            .apply_action(f.acct, thrid, Scope::Mail, Action::Archive)
            .unwrap();
        f.store.start_op(a.ops[0]).unwrap();
        f.store.finish_op(a.ops[0]).unwrap();
        ids.push(a.ops[0]);
    }
    assert_ne!(ids[0], ids[1]);
    let u = f.store.undo(f.acct, &ids[1..]).unwrap();
    assert_eq!(u.threads, vec![8]);
}

#[test]
fn undo_leaves_another_accounts_op_alone() {
    let mut f = fixture();
    let m = [meta(1, 7, 100, Flags::empty(), &["\\Inbox"])];
    f.store.upsert_messages(f.acct, f.all_mail, &m).unwrap();
    let other = f.store.ensure_account("other@example.com").unwrap();
    let all = f.store.ensure_special_folder(other, "\\All").unwrap();
    f.store.upsert_messages(other, all, &m).unwrap();
    let a = f
        .store
        .apply_action(f.acct, 7, Scope::Mail, Action::Archive)
        .unwrap();
    let u = f.store.undo(other, &a.ops).unwrap();
    assert!(u.ops.is_empty() && u.threads.is_empty(), "{u:?}");
    // Its own account can still undo it.
    assert_eq!(f.store.undo(f.acct, &a.ops).unwrap().threads, vec![7]);
}

const STARRED: &str = "\\Starred";

/// Message ids with a star, checked in the flag and in the label.
fn starred(f: &Fixture, thrid: u64) -> Vec<u64> {
    f.store
        .thread_messages(f.acct, thrid)
        .unwrap()
        .iter()
        .filter(|m| {
            let flag = m.flags.contains(Flags::FLAGGED);
            assert_eq!(flag, m.labels.iter().any(|l| l == STARRED));
            flag
        })
        .map(|m| m.gm_msgid)
        .collect()
}

fn star_rows(f: &Fixture, view: View) -> Vec<(u64, bool)> {
    f.store
        .list_threads(f.acct, view, None, 50)
        .unwrap()
        .iter()
        .map(|t| (t.thrid, t.starred))
        .collect()
}

#[test]
fn star_takes_the_newest_message_that_is_no_draft() {
    let mut f = fixture();
    // Stored newest first: the row order must not decide.
    let metas = [
        meta(3, 10, 300, Flags::SEEN, &["\\Draft"]),
        meta(2, 10, 200, Flags::SEEN, &[INBOX]),
        meta(1, 10, 100, Flags::SEEN, &[INBOX]),
        meta(4, 11, 50, Flags::SEEN, &["\\Draft"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let star = |f: &mut Fixture, thrid| {
        f.store
            .apply_action(f.acct, thrid, Scope::Mail, Action::Star)
            .unwrap()
    };
    let a = star(&mut f, 10);
    assert_eq!((a.ops.len(), a.threads), (1, vec![10]));
    assert_eq!(starred(&f, 10), [2]);
    let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
    assert_eq!((op.kind, msgids(op)), (OpKind::SetStarred(true), vec![2]));
    assert_eq!(star_rows(&f, View::Starred), [(10, true)]);
    assert_eq!(star_rows(&f, View::All), [(10, true), (11, false)]);
    // Again: nothing to change.
    assert!(star(&mut f, 10).ops.is_empty());
    // A conversation of drafts only still gets one.
    star(&mut f, 11);
    assert_eq!(starred(&f, 11), [4]);
}

#[test]
fn unstar_clears_the_conversation_and_undo_brings_back_the_same_stars() {
    for finished in [false, true] {
        let mut f = fixture();
        let on = Flags::SEEN | Flags::FLAGGED;
        let metas = [
            meta(1, 10, 100, on, &[INBOX, STARRED]),
            meta(2, 10, 200, Flags::SEEN, &[INBOX]),
            meta(3, 10, 300, on, &[INBOX, STARRED]),
        ];
        f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
        let a = f
            .store
            .apply_action(f.acct, 10, Scope::Mail, Action::Unstar)
            .unwrap();
        assert!(starred(&f, 10).is_empty());
        assert!(star_rows(&f, View::Starred).is_empty());
        let op = &f.store.due_ops(f.acct, 0).unwrap()[0];
        assert_eq!(
            (op.kind, msgids(op)),
            (OpKind::SetStarred(false), vec![1, 3])
        );
        if finished {
            f.store.start_op(a.ops[0]).unwrap();
            f.store.finish_op_with_uids(f.acct, a.ops[0], &[]).unwrap();
        }
        f.store.undo(f.acct, &a.ops).unwrap();
        assert_eq!(starred(&f, 10), [1, 3]);
        let left: Vec<_> = f
            .store
            .due_ops(f.acct, 0)
            .unwrap()
            .iter()
            .map(|o| (o.kind, msgids(o)))
            .collect();
        let back = (OpKind::SetStarred(true), vec![1, 3]);
        assert_eq!(left, if finished { vec![back] } else { vec![] });
    }
}

#[test]
fn a_star_on_one_message_leaves_the_others_alone() {
    let mut f = fixture();
    let metas = [
        meta(1, 10, 100, Flags::SEEN, &[INBOX]),
        meta(2, 10, 200, Flags::empty(), &[INBOX]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let a = f.store.apply_star(f.acct, 1, true).unwrap();
    assert_eq!((a.ops.len(), a.threads), (1, vec![10]));
    assert_eq!(starred(&f, 10), [1]);
    assert!(f.store.apply_star(f.acct, 1, true).unwrap().ops.is_empty());
    assert!(f.store.apply_star(f.acct, 99, true).unwrap().ops.is_empty());
    f.store.apply_star(f.acct, 1, false).unwrap();
    assert!(starred(&f, 10).is_empty());
    let (flags, labels) = flags_labels(&f, 1, 10);
    assert_eq!((flags, labels), (Flags::SEEN, vec![INBOX.to_string()]));
}

#[test]
fn a_star_in_trash_does_not_count_for_the_list() {
    let mut f = fixture();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    f.store
        .upsert_messages(
            f.acct,
            f.all_mail,
            &[meta(1, 10, 100, Flags::SEEN, &[INBOX])],
        )
        .unwrap();
    f.store
        .upsert_messages(
            f.acct,
            trash,
            &[meta(2, 10, 200, Flags::FLAGGED, &[STARRED])],
        )
        .unwrap();
    assert_eq!(star_rows(&f, View::All), [(10, false)]);
    assert!(star_rows(&f, View::Starred).is_empty());
}

#[test]
fn small_views_page_through_their_threads_once() {
    let mut f = fixture();
    let metas: Vec<_> = (1..=12u64)
        .map(|i| {
            let on = if i % 2 == 0 {
                Flags::FLAGGED
            } else {
                Flags::SEEN
            };
            let labels: &[&str] = if i % 2 == 0 { &[STARRED] } else { &[] };
            // Threads of two; pairs of threads share a date.
            meta(i, i.div_ceil(2), (i / 4) as i64, on, labels)
        })
        .collect();
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    for (folder, first) in [("\\Trash", 100u64), ("\\Junk", 200)] {
        let id = f.store.ensure_special_folder(f.acct, folder).unwrap();
        let metas: Vec<_> = (first..first + 6)
            .map(|i| meta(i, i, (i / 3) as i64, Flags::empty(), &[]))
            .collect();
        f.store.upsert_messages(f.acct, id, &metas).unwrap();
    }
    let all = |view: View| {
        let mut out = Vec::new();
        let mut cursor = None;
        loop {
            let page = f
                .store
                .list_threads(f.acct, view.clone(), cursor, 4)
                .unwrap();
            let Some(last) = page.last() else { break };
            cursor = Some(ThreadCursor {
                last_date: last.last_date,
                thrid: last.thrid,
            });
            out.extend(page.iter().map(|t| t.thrid));
        }
        out
    };
    assert_eq!(all(View::Starred), [6, 5, 4, 3, 2, 1]);
    assert_eq!(all(View::Trash), [105, 104, 103, 102, 101, 100]);
    assert_eq!(all(View::Spam), [205, 204, 203, 202, 201, 200]);
}

#[test]
fn unread_filter_keeps_what_was_read_meanwhile() {
    let mut f = fixture();
    let metas: Vec<_> = (1..=8u64)
        .map(|i| {
            let seen = if i % 2 == 0 {
                Flags::SEEN
            } else {
                Flags::empty()
            };
            meta(i, i, i as i64, seen, &[INBOX])
        })
        .collect();
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let primary = || View::Inbox(Category::Primary);
    let list = |f: &Fixture, keep: &[u64]| {
        let mut out = Vec::new();
        let mut cursor = None;
        loop {
            let page = f
                .store
                .list_unread_threads(f.acct, primary(), keep, cursor, 2)
                .unwrap();
            let Some(last) = page.last() else { break };
            cursor = Some(ThreadCursor {
                last_date: last.last_date,
                thrid: last.thrid,
            });
            out.extend(page.iter().map(|t| t.thrid));
        }
        out
    };
    assert_eq!(list(&f, &[]), [7, 5, 3, 1]);
    for (thrid, action) in [
        (5, Action::MarkRead),
        (3, Action::MarkRead),
        (7, Action::Archive),
    ] {
        f.store
            .apply_action(f.acct, thrid, Scope::Mail, action)
            .unwrap();
    }
    assert_eq!(list(&f, &[]), [1]);
    // Archived mail leaves the Inbox, kept or not.
    assert_eq!(list(&f, &[5, 7]), [5, 1]);
}
