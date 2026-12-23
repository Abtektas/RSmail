mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::gmail::SpecialUse;
use roligmail_core::store::{Category, Flags, View};
use roligmail_core::sync::initial;
use roligmail_core::testing::FakeImap;

fn imap_with(n: u64) -> FakeImap {
    let mut imap = FakeImap::new();
    for i in 1..=n {
        imap.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
    }
    imap
}

fn count(f: &Fixture, view: View) -> usize {
    f.store
        .list_threads(f.acct, view, None, 10_000)
        .unwrap()
        .len()
}

fn all_ranges(imap: &FakeImap) -> Vec<std::ops::RangeInclusive<u32>> {
    imap.fetch_meta_calls()
        .into_iter()
        .filter(|(f, _)| *f == SpecialUse::All)
        .map(|(_, r)| r)
        .collect()
}

#[tokio::test]
async fn initial_sync_newest_first_windows() {
    let mut f = fixture();
    let mut imap = imap_with(1200);
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    assert_eq!(all_ranges(&imap), vec![701..=1200, 201..=700, 1..=200]);
    assert_eq!(count(&f, View::All), 1200);
    let st = f.store.folder_state(f.all_mail).unwrap();
    assert_eq!(st.synced_min_uid, Some(1));
}

#[tokio::test]
async fn cursor_persisted_per_window() {
    let mut f = fixture();
    let mut imap = imap_with(1200);
    imap.fail_after(2); // select and the first window succeed
    assert!(
        initial::run(&mut imap, &mut f.store, f.acct, 500)
            .await
            .is_err()
    );
    let st = f.store.folder_state(f.all_mail).unwrap();
    assert_eq!(st.synced_min_uid, Some(701));
    assert_eq!(count(&f, View::All), 500);
}

#[tokio::test]
async fn interrupted_window_resumes_without_duplicates() {
    let mut f = fixture();
    let mut imap = imap_with(1200);
    imap.fail_after(2);
    assert!(
        initial::run(&mut imap, &mut f.store, f.acct, 500)
            .await
            .is_err()
    );
    imap.clear_calls();
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    assert_eq!(all_ranges(&imap), vec![201..=700, 1..=200]);
    assert_eq!(count(&f, View::All), 1200);
}

#[tokio::test]
async fn select_state_saved_before_fetch() {
    let mut f = fixture();
    let mut imap = imap_with(1200);
    imap.set_uidvalidity(77);
    imap.fail_after(1); // only select succeeds
    assert!(
        initial::run(&mut imap, &mut f.store, f.acct, 500)
            .await
            .is_err()
    );
    let st = f.store.folder_state(f.all_mail).unwrap();
    assert_eq!(st.uidvalidity, 77);
    assert_eq!(st.uidnext, 1201);
    assert!(st.highestmodseq > 0);
    assert_eq!(st.synced_min_uid, None);
}

#[tokio::test]
async fn resume_keeps_the_original_modseq() {
    // Changes during an interrupted sync must still be seen by the first
    // incremental pass, so a resumed sync must not move HIGHESTMODSEQ up.
    let mut f = fixture();
    let mut imap = imap_with(1200);
    imap.fail_after(2);
    assert!(
        initial::run(&mut imap, &mut f.store, f.acct, 500)
            .await
            .is_err()
    );
    let before = f.store.folder_state(f.all_mail).unwrap().highestmodseq;
    imap.set_labels(1000, &["\\Inbox", "Work"]);
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    assert_eq!(
        f.store.folder_state(f.all_mail).unwrap().highestmodseq,
        before
    );
}

#[tokio::test]
async fn categories_backfilled() {
    let mut f = fixture();
    let mut imap = imap_with(5);
    imap.set_category(1, "primary");
    imap.set_category(2, "promotions");
    imap.set_category(3, "social");
    imap.set_category(4, "updates");
    imap.set_category(5, "forums");
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    initial::backfill_from_search(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let ids = |v| {
        f.store
            .list_threads(f.acct, v, None, 50)
            .unwrap()
            .into_iter()
            .map(|t| t.thrid)
            .collect::<Vec<_>>()
    };
    // Categories without a tab of their own are listed in Primary.
    assert_eq!(ids(View::Inbox(Category::Primary)), vec![5, 4, 3, 1]);
    assert_eq!(ids(View::Inbox(Category::Promotions)), vec![2]);
}

#[tokio::test]
async fn spam_and_trash_synced_headers_only() {
    let mut f = fixture();
    let mut imap = imap_with(2);
    for i in 1..=3u64 {
        let mut m = meta(1000 + i, 1000 + i, i as i64, Flags::empty(), &[]);
        m.uid = i as u32;
        imap.add_to(SpecialUse::Junk, m);
    }
    for i in 1..=2u64 {
        let mut m = meta(2000 + i, 2000 + i, i as i64, Flags::empty(), &[]);
        m.uid = i as u32;
        imap.add_to(SpecialUse::Trash, m);
    }
    initial::run(&mut imap, &mut f.store, f.acct, 2)
        .await
        .unwrap();
    let junk: Vec<_> = imap
        .fetch_meta_calls()
        .into_iter()
        .filter(|(f, _)| *f == SpecialUse::Junk)
        .map(|(_, r)| r)
        .collect();
    assert_eq!(junk, vec![2..=3, 1..=1]);
    assert_eq!(count(&f, View::Spam), 3);
    assert_eq!(count(&f, View::Trash), 2);
    assert_eq!(count(&f, View::All), 2);
    assert_eq!(imap.fetch_raw_calls(), 0);
}

#[tokio::test]
async fn attachment_marker_known_before_the_body_downloads() {
    // Bodies of old or very large mails may wait a long time; Gmail's own
    // `has:attachment` gives the list marker meanwhile.
    let mut f = fixture();
    let mut imap = imap_with(3);
    imap.set_search_result("has:attachment", &[2]);
    initial::run(&mut imap, &mut f.store, f.acct, 500)
        .await
        .unwrap();
    initial::backfill_from_search(&mut imap, &mut f.store, f.acct)
        .await
        .unwrap();
    let marked: Vec<u64> = f
        .store
        .list_threads(f.acct, View::All, None, 50)
        .unwrap()
        .into_iter()
        .filter(|t| t.has_attachments)
        .map(|t| t.thrid)
        .collect();
    assert_eq!(marked, vec![2]);
}
