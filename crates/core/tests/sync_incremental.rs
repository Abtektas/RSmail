mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::events::EventBus;
use roligmail_core::gmail::SpecialUse;
use roligmail_core::ops;
use roligmail_core::store::{Action, BodyState, Category, Flags, Scope, View};
use roligmail_core::sync::{incremental, initial, with_reconnect};
use roligmail_core::testing::FakeImap;
use roligmail_core::{AuthError, CoreError};

fn add(imap: &mut FakeImap, from: u64, to: u64) {
    for i in from..=to {
        imap.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
    }
}

async fn synced(n: u64) -> (Fixture, FakeImap) {
    let mut f = fixture();
    let mut imap = FakeImap::new();
    add(&mut imap, 1, n);
    initial::run(&mut imap, &mut f.store, f.acct, 5000)
        .await
        .unwrap();
    imap.clear_calls();
    (f, imap)
}

fn count(f: &Fixture, view: View) -> usize {
    f.store
        .list_threads(f.acct, view, None, 100_000)
        .unwrap()
        .len()
}

#[tokio::test]
async fn new_mail_detected_by_uidnext() {
    let (mut f, mut imap) = synced(5).await;
    add(&mut imap, 6, 7);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.new, vec![6, 7]);
    assert!(imap.fetch_meta_calls().contains(&(SpecialUse::All, 6..=7)));
    assert_eq!(count(&f, View::All), 7);
}

#[tokio::test]
async fn label_change_detected_by_changedsince() {
    let (mut f, mut imap) = synced(5).await;
    imap.set_labels(3, &["\\Inbox", "Work"]);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.changed, vec![3]);
    let work = f
        .store
        .list_threads(f.acct, View::Label("Work".into()), None, 10)
        .unwrap();
    assert_eq!(work.iter().map(|t| t.thrid).collect::<Vec<_>>(), vec![3]);
}

#[tokio::test]
async fn changedsince_is_chunked() {
    let (mut f, mut imap) = synced(25_000).await;
    imap.set_labels(10, &["Work"]);
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let all: Vec<_> = imap
        .fetch_changed_calls()
        .into_iter()
        .filter(|(f, _, _)| *f == SpecialUse::All)
        .map(|(_, _, r)| r)
        .collect();
    assert_eq!(all, vec![1..=10_000, 10_001..=20_000, 20_001..=25_000]);
}

#[tokio::test]
async fn expunge_detected_when_count_differs() {
    let (mut f, mut imap) = synced(5).await;
    imap.expunge(2);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.removed, vec![2]);
    assert_eq!(count(&f, View::All), 4);
    assert_eq!(imap.search_all_calls(), 1);
    // The removed message is gone from search too.
    assert!(f.store.search(f.acct, "subject 2", 10).unwrap().is_empty());
}

#[tokio::test]
async fn no_search_all_when_count_matches() {
    let (mut f, mut imap) = synced(5).await;
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(imap.search_all_calls(), 0);
    assert!(r.new.is_empty() && r.changed.is_empty() && r.removed.is_empty());
    // Nothing changed on the server, so no CHANGEDSINCE round trips.
    assert!(imap.fetch_changed_calls().is_empty());
}

#[tokio::test]
async fn move_to_trash_keeps_the_row() {
    let (mut f, mut imap) = synced(3).await;
    f.store.set_body_state(f.acct, 2, BodyState::Ready).unwrap();
    imap.move_to(2, SpecialUse::Trash);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(r.removed.is_empty(), "moved, not removed: {r:?}");
    assert_eq!(count(&f, View::Trash), 1);
    assert_eq!(count(&f, View::All), 2);
    assert_eq!(f.store.body_state(f.acct, 2).unwrap(), BodyState::Ready);
}

#[tokio::test]
async fn uidvalidity_change_remaps_keeps_bodies() {
    let (mut f, mut imap) = synced(5).await;
    f.store.set_body_state(f.acct, 1, BodyState::Ready).unwrap();
    imap.renumber(1000, 9);
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(f.store.folder_state(f.all_mail).unwrap().uidvalidity, 9);
    assert_eq!(f.store.body_state(f.acct, 1).unwrap(), BodyState::Ready);
    assert_eq!(
        f.store.message_location(f.acct, 1).unwrap(),
        Some((f.all_mail, 1001))
    );
    assert_eq!(count(&f, View::All), 5);
}

#[tokio::test]
async fn deep_catches_change_missed_by_modseq() {
    let (mut f, mut imap) = synced(5).await;
    imap.set_labels_silently(2, &["\\Inbox", "Hidden"]);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(r.changed.is_empty());
    let r = incremental::deep(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.changed, vec![2]);
    assert!(
        f.store
            .folder_state(f.all_mail)
            .unwrap()
            .last_full_reconcile_at
            .is_some()
    );
}

#[tokio::test]
async fn deep_removes_ghosts() {
    let (mut f, mut imap) = synced(5).await;
    imap.expunge(4);
    let r = incremental::deep(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.removed, vec![4]);
    assert_eq!(count(&f, View::All), 4);
}

#[tokio::test]
async fn expired_token_reconnects_and_resumes() {
    let (mut f, mut imap) = synced(5).await;
    add(&mut imap, 6, 6);
    imap.fail_with(CoreError::Auth(AuthError::Network("token expired".into())));
    let mut reconnects = 0;
    let r = with_reconnect(
        &mut imap,
        async |_| {
            reconnects += 1;
            Ok(())
        },
        async |i| incremental::shallow(i, &mut f.store, f.acct).await,
    )
    .await
    .unwrap();
    assert_eq!(reconnects, 1);
    assert_eq!(r.new, vec![6]);
}

#[tokio::test]
async fn invalid_grant_is_not_retried() {
    let (mut f, mut imap) = synced(1).await;
    imap.fail_with(CoreError::Auth(AuthError::InvalidGrant));
    let mut reconnects = 0;
    let err = with_reconnect(
        &mut imap,
        async |_| {
            reconnects += 1;
            Ok(())
        },
        async |i| incremental::shallow(i, &mut f.store, f.acct).await,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::Auth(AuthError::InvalidGrant)));
    assert_eq!(reconnects, 0);
}

#[tokio::test]
async fn uidvalidity_change_drops_rows_gone_meanwhile() {
    let (mut f, mut imap) = synced(5).await;
    imap.expunge(3);
    imap.renumber(1000, 9);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.removed, vec![3]);
    assert_eq!(count(&f, View::All), 4);
}

#[tokio::test]
async fn report_lists_touched_threads() {
    let (mut f, mut imap) = synced(5).await;
    imap.add(meta(6, 2, 6, Flags::empty(), &["\\Inbox"])); // reply in thread 2
    imap.set_labels(4, &["Work"]);
    imap.expunge(5);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.threads, vec![2, 4, 5]);
}

fn local_labels(f: &Fixture, thrid: u64) -> Vec<String> {
    f.store.thread_messages(f.acct, thrid).unwrap()[0]
        .labels
        .clone()
}

#[tokio::test]
async fn pending_op_shields_labels_from_sync() {
    let (mut f, mut imap) = synced(5).await;
    f.store
        .apply_action(f.acct, 3, Scope::Mail, Action::Archive)
        .unwrap();
    // The server still has \Inbox, and a newer modseq.
    imap.set_labels(3, &["\\Inbox", "Work"]);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(!r.changed.contains(&3), "{:?}", r.changed);
    assert!(!r.threads.contains(&3));
    assert!(!local_labels(&f, 3).contains(&"\\Inbox".to_string()));
}

#[tokio::test]
async fn pending_trash_row_survives_sync() {
    let (mut f, mut imap) = synced(3).await;
    f.store
        .apply_action(f.acct, 2, Scope::Mail, Action::Trash)
        .unwrap();
    let trash = f.store.folder_id(f.acct, "\\Trash").unwrap().unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((trash, 0))
    );
    incremental::deep(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((trash, 0)),
        "row with an unknown Trash UID is kept"
    );
}

#[tokio::test]
async fn after_done_server_state_wins() {
    let (mut f, mut imap) = synced(5).await;
    let bus = EventBus::new();
    f.store
        .apply_action(f.acct, 3, Scope::Mail, Action::Archive)
        .unwrap();
    // Every uid of the fake equals its msgid; trust the folder as synced.
    ops::drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    // Someone adds the label back in Gmail web.
    imap.set_labels(3, &["\\Inbox"]);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(r.changed.contains(&3));
    assert!(local_labels(&f, 3).contains(&"\\Inbox".to_string()));
}

fn trash_id(f: &Fixture) -> i64 {
    f.store.folder_id(f.acct, "\\Trash").unwrap().unwrap()
}

#[tokio::test]
async fn uid0_row_not_deleted_by_remove_missing() {
    // Msg 2 lost its UID locally (a reset or a revert) and has no op.
    let (mut f, mut imap) = synced(3).await;
    let mut m = meta(2, 2, 2, Flags::empty(), &["\\Inbox"]);
    m.uid = 0;
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    let r = incremental::reconcile(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(r.removed.is_empty(), "{r:?}");
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((f.all_mail, 0))
    );
    // The next pass finds it again by message id.
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((f.all_mail, 2))
    );
}

#[tokio::test]
async fn uid0_row_gone_from_gmail_is_removed() {
    let (mut f, mut imap) = synced(3).await;
    let mut m = meta(2, 2, 2, Flags::empty(), &["\\Inbox"]);
    m.uid = 0;
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    imap.expunge(2);
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.removed, vec![2]);
    assert_eq!(f.store.message_location(f.acct, 2).unwrap(), None);
}

#[tokio::test]
async fn pending_trash_upsert_then_drain_one_row_real_uid() {
    let (mut f, mut imap) = synced(3).await;
    let bus = EventBus::new();
    f.store
        .apply_action(f.acct, 2, Scope::Mail, Action::Trash)
        .unwrap();
    // The server copy is already in Trash when the shallow pass runs.
    imap.move_to(2, SpecialUse::Trash);
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let r = ops::drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    assert_eq!((r.done, r.failed), (1, 0));
    assert_eq!(f.store.thread_messages(f.acct, 2).unwrap().len(), 1);
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((trash_id(&f), 1))
    );
}

#[tokio::test]
async fn trash_then_unread_in_trash_then_undo_ends_in_all_mail() {
    let (mut f, mut imap) = synced(3).await;
    let bus = EventBus::new();
    f.store
        .apply_action(f.acct, 2, Scope::Mail, Action::MarkRead)
        .unwrap();
    ops::drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    let trash = f
        .store
        .apply_action(f.acct, 2, Scope::Mail, Action::Trash)
        .unwrap();
    f.store
        .apply_action(f.acct, 2, Scope::Trash, Action::MarkUnread)
        .unwrap();
    f.store.undo(f.acct, &trash.ops).unwrap();
    // Mark unread finds nothing in Gmail's Trash and reverts to its prior:
    // Trash, UID 0.
    ops::drain(&mut imap, &mut f.store, f.acct, &bus, 0)
        .await
        .unwrap();
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(
        f.store.message_location(f.acct, 2).unwrap(),
        Some((f.all_mail, 2))
    );
}

#[tokio::test]
async fn deep_reconcile_stops_between_steps_and_resumes() {
    // A queued action must not wait for a whole deep reconcile, which takes
    // minutes on a large mailbox: it stops between steps and goes on later.
    let (mut f, mut imap) = synced(3).await;
    imap.set_labels(3, &[]);
    let mut cur = incremental::ReconcileCursor::default();
    let (mut calls, mut changed) = (0, Vec::new());
    loop {
        calls += 1;
        let (r, done) =
            incremental::reconcile_until(&mut imap, &mut f.store, f.acct, &mut cur, || true)
                .await
                .unwrap();
        changed.extend(r.changed);
        if done {
            break;
        }
        assert!(calls < 10, "no progress: {cur:?}");
    }
    assert!(calls > 1, "never stopped");
    assert!(changed.contains(&3));
    assert!(!local_labels(&f, 3).contains(&"\\Inbox".to_string()));
}

#[tokio::test]
async fn deep_reconcile_resume_restarts_folder_after_uidvalidity_change() {
    // A deep reconcile stopped mid-folder must not go on from its old UID
    // position once the folder got a new UIDVALIDITY: the UIDs it already
    // passed now name other messages.
    let mut f = fixture();
    let mut imap = FakeImap::new();
    add(&mut imap, 1, 2);
    imap.renumber_in(SpecialUse::All, 1, |u| if u == 2 { 15_000 } else { u });
    initial::run(&mut imap, &mut f.store, f.acct, 5000)
        .await
        .unwrap();
    imap.clear_calls();

    // Stop right after the first flag chunk of All Mail (UIDs 1..=10000).
    let mut cur = incremental::ReconcileCursor::default();
    for _ in 0..10 {
        incremental::reconcile_until(&mut imap, &mut f.store, f.acct, &mut cur, || true)
            .await
            .unwrap();
        if imap
            .fetch_changed_calls()
            .iter()
            .any(|(folder, _, r)| *folder == SpecialUse::All && *r == (1..=10_000))
        {
            break;
        }
    }

    // Gmail renumbers All Mail; a shallow pass picks up the new UIDs.
    imap.renumber_in(SpecialUse::All, 9, |u| if u == 15_000 { 2 } else { u });
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    // A change only a full compare finds (no MODSEQ bump), below the old
    // cursor position.
    imap.set_labels_silently(1, &[]);

    while !incremental::reconcile_until(&mut imap, &mut f.store, f.acct, &mut cur, || false)
        .await
        .unwrap()
        .1
    {}
    assert!(!local_labels(&f, 1).contains(&"\\Inbox".to_string()));
}

#[tokio::test]
async fn deep_reconcile_steps_are_short() {
    // A full flag fetch of 10k dense UIDs took up to 7.5 s on the real
    // mailbox, and new mail waits for the step in progress: deep steps
    // cover at most 2 500 UIDs.
    let (mut f, mut imap) = synced(6_000).await;
    incremental::reconcile(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let full: Vec<_> = imap
        .fetch_changed_calls()
        .into_iter()
        .filter(|(_, since, _)| *since == 0)
        .map(|(_, _, r)| r)
        .collect();
    assert_eq!(full, vec![1..=2_500, 2_501..=5_000, 5_001..=6_000]);
}

fn promotions(f: &Fixture) -> usize {
    count(f, View::Inbox(Category::Promotions))
}

#[tokio::test]
async fn new_mail_has_its_category() {
    let (mut f, mut imap) = synced(5).await;
    add(&mut imap, 6, 7);
    imap.set_category(6, "promotions");
    imap.set_category(7, "primary");
    let r = incremental::new_mail(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.new, vec![6, 7]);
    assert_eq!(promotions(&f), 1);
    assert_eq!(imap.search_raw_calls(), 2, "stops when all are known");
}

#[tokio::test]
async fn failed_category_search_still_reports_new_mail() {
    let (mut f, mut imap) = synced(5).await;
    add(&mut imap, 6, 6);
    imap.set_category(6, "promotions");
    imap.fail_command("SEARCH_RAW", CoreError::Imap("search failed".into()));
    let r = incremental::new_mail(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(r.new, vec![6]);
    assert_eq!(promotions(&f), 0);
}

#[tokio::test]
async fn category_gmail_did_not_know_at_first_is_looked_up_again() {
    let (mut f, mut imap) = synced(5).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    imap.add(meta(6, 6, now, Flags::empty(), &["\\Inbox"]));
    imap.add(meta(7, 7, now, Flags::empty(), &["\\Sent"]));
    incremental::new_mail(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(promotions(&f), 0);
    imap.set_category(6, "promotions");
    let r = incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert!(r.new.is_empty());
    assert_eq!((r.changed, r.threads), (vec![6], vec![6]));
    assert_eq!(promotions(&f), 1);
    // Only the Inbox is looked up, and nothing once all are known.
    imap.clear_calls();
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(imap.search_raw_calls(), 0);
}

#[tokio::test]
async fn old_mail_without_a_category_is_left_to_the_deep_reconcile() {
    let (mut f, mut imap) = synced(5).await; // dated 1970, no category
    incremental::shallow(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    assert_eq!(imap.search_raw_calls(), 0);
}
