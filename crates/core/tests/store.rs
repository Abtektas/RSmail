mod common;

use common::{fixture, meta};
use roligmail_core::store::{Category, Flags, Store, ThreadCursor, View};
use std::collections::HashSet;

fn pragma<T: rusqlite::types::FromSql>(path: &std::path::Path, name: &str) -> T {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn open_sets_wal() {
    let f = fixture();
    let mode: String = pragma(&f.dir.path().join("mail.db"), "journal_mode");
    assert_eq!(mode, "wal");
}

#[test]
fn migrations_idempotent() {
    let f = fixture();
    let path = f.dir.path().join("mail.db");
    drop(f.store);
    let v1: i64 = pragma(&path, "user_version");
    assert!(v1 >= 1);
    Store::open(&path).unwrap();
    Store::open(&path).unwrap();
    assert_eq!(pragma::<i64>(&path, "user_version"), v1);
}

#[test]
fn backup_before_migrate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE legacy(x); INSERT INTO legacy VALUES (42);")
        .unwrap();
    Store::open(&path).unwrap();
    let bak = dir.path().join("mail.db.bak");
    assert!(bak.exists());
    let x: i64 = rusqlite::Connection::open(&bak)
        .unwrap()
        .query_row("SELECT x FROM legacy", [], |r| r.get(0))
        .unwrap();
    assert_eq!(x, 42);
    assert_eq!(pragma::<i64>(&bak, "user_version"), 0);
}

#[test]
fn upsert_same_msgid_twice_is_one_row() {
    let mut f = fixture();
    let m = meta(1, 10, 100, Flags::empty(), &["\\Inbox"]);
    f.store
        .upsert_messages(f.acct, f.all_mail, std::slice::from_ref(&m))
        .unwrap();
    let mut m2 = m;
    m2.flags = Flags::SEEN;
    f.store.upsert_messages(f.acct, f.all_mail, &[m2]).unwrap();
    let all = f.store.list_threads(f.acct, View::All, None, 50).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].message_count, 1);
    assert_eq!(all[0].unread_count, 0);
}

#[test]
fn threads_summary_updates() {
    let mut f = fixture();
    let metas = [
        meta(1, 7, 100, Flags::SEEN, &["\\Inbox"]),
        meta(2, 7, 300, Flags::empty(), &["\\Inbox"]),
        meta(3, 7, 200, Flags::FLAGGED, &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let t = f.store.list_threads(f.acct, View::All, None, 50).unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].thrid, 7);
    assert_eq!(t[0].message_count, 3);
    assert_eq!(t[0].unread_count, 2);
    assert_eq!(t[0].last_date, 300);
}

#[test]
fn inbox_primary_excludes_promotions() {
    let mut f = fixture();
    let metas = [
        meta(1, 1, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 2, 200, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    f.store.set_category(f.acct, 2, "promotions").unwrap();
    let primary = f
        .store
        .list_threads(f.acct, View::Inbox(Category::Primary), None, 50)
        .unwrap();
    assert_eq!(primary.iter().map(|t| t.thrid).collect::<Vec<_>>(), vec![1]);
    let promos = f
        .store
        .list_threads(f.acct, View::Inbox(Category::Promotions), None, 50)
        .unwrap();
    assert_eq!(promos.iter().map(|t| t.thrid).collect::<Vec<_>>(), vec![2]);
}

#[test]
fn keyset_pagination_no_overlap() {
    let mut f = fixture();
    // Some threads share a date, so the cursor must break ties by thrid.
    let metas: Vec<_> = (1..=250u64)
        .map(|i| meta(i, i, (i / 3) as i64, Flags::empty(), &["\\Inbox"]))
        .collect();
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let mut seen = HashSet::new();
    let mut cursor: Option<ThreadCursor> = None;
    loop {
        let page = f
            .store
            .list_threads(f.acct, View::All, cursor, 100)
            .unwrap();
        if page.is_empty() {
            break;
        }
        for t in &page {
            assert!(seen.insert(t.thrid), "thread {} seen twice", t.thrid);
        }
        let last = page.last().unwrap();
        cursor = Some(ThreadCursor {
            last_date: last.last_date,
            thrid: last.thrid,
        });
    }
    assert_eq!(seen.len(), 250);
}

#[test]
fn folder_state_roundtrip() {
    let mut f = fixture();
    let mut s = f.store.folder_state(f.all_mail).unwrap();
    s.uidvalidity = 5;
    s.uidnext = 900;
    s.highestmodseq = 123_456;
    s.synced_min_uid = Some(400);
    f.store.save_folder_state(f.all_mail, &s).unwrap();
    assert_eq!(f.store.folder_state(f.all_mail).unwrap(), s);
}

fn body(text: &str) -> roligmail_core::mime::ParsedMessage {
    roligmail_core::mime::ParsedMessage {
        text: Some(text.into()),
        html: None,
        parts: vec![],
        warnings: vec![],
    }
}

#[test]
fn thread_row_has_newest_snippet() {
    use roligmail_core::blobs::BlobHash;
    let mut f = fixture();
    let metas = [
        meta(1, 7, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 7, 200, Flags::empty(), &["\\Inbox"]),
        meta(3, 8, 50, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let h = BlobHash("00".into());
    f.store
        .store_body(f.acct, 1, &h, 1, &body("old body"))
        .unwrap();
    f.store
        .store_body(f.acct, 2, &h, 1, &body("new body"))
        .unwrap();
    let t = f.store.list_threads(f.acct, View::All, None, 50).unwrap();
    assert_eq!(t[0].thrid, 7);
    assert_eq!(t[0].snippet.as_deref(), Some("new body"));
    assert_eq!(t[1].thrid, 8);
    assert_eq!(t[1].snippet, None);
}

#[test]
fn unread_threads_counts_unseen_conversations_per_view() {
    let mut f = fixture();
    let metas = [
        meta(1, 1, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 1, 110, Flags::empty(), &["\\Inbox"]),
        meta(3, 3, 120, Flags::SEEN, &["\\Inbox"]),
        meta(4, 4, 130, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    f.store.set_category(f.acct, 4, "promotions").unwrap();
    let count = |v| f.store.unread_threads(f.acct, v).unwrap();
    assert_eq!(count(View::Inbox(Category::Primary)), 1);
    assert_eq!(count(View::Inbox(Category::Promotions)), 1);
    assert_eq!(count(View::Spam), 0);
}

#[test]
fn inbox_messages_gives_headers_oldest_first() {
    let mut f = fixture();
    let mut named = meta(1, 1, 200, Flags::empty(), &["\\Inbox"]);
    named.from_name = Some("Alice".into());
    named.from_email = Some("alice@example.com".into());
    let metas = [
        named,
        meta(2, 2, 100, Flags::SEEN, &["\\Inbox"]),
        meta(3, 3, 300, Flags::empty(), &["\\Inbox"]),
        meta(4, 4, 400, Flags::empty(), &[]), // archived since
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    f.store.set_category(f.acct, 3, "promotions").unwrap();
    let got = f.store.inbox_messages(f.acct, &[1, 2, 3, 4, 99]).unwrap();
    let rows: Vec<_> = got
        .iter()
        .map(|m| (m.thrid, m.unread, m.category))
        .collect();
    assert_eq!(
        rows,
        [
            (2, false, Category::Primary),
            (1, true, Category::Primary),
            (3, true, Category::Promotions),
        ]
    );
    assert_eq!(got[1].subject, "Subject 1");
    assert_eq!(got[1].from.name.as_deref(), Some("Alice"));
    assert_eq!(got[1].from.address.as_deref(), Some("alice@example.com"));
}

#[test]
fn unread_of_keeps_threads_with_unread_mail_in_the_view() {
    let mut f = fixture();
    let metas = [
        meta(1, 1, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 2, 110, Flags::SEEN, &["\\Inbox"]),
        meta(3, 3, 120, Flags::empty(), &[]), // archived
        meta(4, 4, 130, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let primary = View::Inbox(Category::Primary);
    let got = f.store.unread_of(f.acct, primary, &[1, 2, 3, 99]).unwrap();
    assert_eq!(got, [1]);
}

#[test]
fn thread_row_flags_attachments() {
    use roligmail_core::blobs::BlobHash;
    let mut f = fixture();
    let metas = [
        meta(1, 7, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 8, 200, Flags::empty(), &["\\Inbox"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let mut with_pdf = body("see file");
    with_pdf.parts.push(roligmail_core::mime::PartInfo {
        idx: 1,
        mime: "application/pdf".into(),
        filename: Some("a.pdf".into()),
        size: 10,
        content_id: None,
        disposition: roligmail_core::mime::Disposition::Attachment,
    });
    let h = BlobHash("00".into());
    f.store.store_body(f.acct, 1, &h, 1, &with_pdf).unwrap();
    let t = f.store.list_threads(f.acct, View::All, None, 50).unwrap();
    assert_eq!((t[0].thrid, t[0].has_attachments), (8, false));
    assert_eq!((t[1].thrid, t[1].has_attachments), (7, true));
}

#[test]
fn mixed_category_thread_shows_in_the_tab_of_its_newest_inbox_message() {
    // Gmail lists a conversation in one tab. An older `promotions` message
    // with a newer `primary` reply belongs in Primary; a sent reply (no
    // \Inbox, no category) does not move it.
    let mut f = fixture();
    let metas = [
        meta(1, 1, 100, Flags::empty(), &["\\Inbox"]),
        meta(2, 1, 200, Flags::empty(), &["\\Inbox"]),
        meta(3, 3, 100, Flags::empty(), &["\\Inbox"]),
        meta(4, 3, 200, Flags::empty(), &["\\Inbox"]),
        meta(5, 3, 300, Flags::SEEN, &["\\Sent"]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    f.store.set_category(f.acct, 1, "promotions").unwrap();
    f.store.set_category(f.acct, 2, "primary").unwrap();
    f.store.set_category(f.acct, 3, "primary").unwrap();
    f.store.set_category(f.acct, 4, "promotions").unwrap();
    let ids = |c| -> Vec<u64> {
        f.store
            .list_threads(f.acct, View::Inbox(c), None, 50)
            .unwrap()
            .iter()
            .map(|t| t.thrid)
            .collect()
    };
    assert_eq!(ids(Category::Primary), vec![1]);
    assert_eq!(ids(Category::Promotions), vec![3]);
    let count = |c| f.store.unread_threads(f.acct, View::Inbox(c)).unwrap();
    assert_eq!(
        (count(Category::Primary), count(Category::Promotions)),
        (1, 1)
    );
}

#[test]
fn sender_fields_stored_and_filled_on_refetch() {
    let mut f = fixture();
    // A row from before the sender columns: only the display string.
    let mut m = meta(1, 10, 100, Flags::empty(), &["\\Inbox"]);
    m.from = "Ann <a@x.no>".into();
    f.store
        .upsert_messages(f.acct, f.all_mail, std::slice::from_ref(&m))
        .unwrap();
    let from = f.store.thread_messages(f.acct, 10).unwrap().remove(0).from;
    assert_eq!((from.name, from.address), (None, None));
    assert_eq!(from.raw, "Ann <a@x.no>");

    m.from_name = Some("Ann".into());
    m.from_email = Some("a@x.no".into());
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    let from = f.store.thread_messages(f.acct, 10).unwrap().remove(0).from;
    assert_eq!(from.address.as_deref(), Some("a@x.no"));
    let t = f.store.list_threads(f.acct, View::All, None, 50).unwrap();
    assert_eq!(t[0].participants, vec![from]);
}

#[test]
fn a_translation_is_kept_until_its_message_goes() {
    use roligmail_core::render::Texts;
    let mut f = fixture();
    let all = [
        meta(1, 1, 100, Flags::empty(), &[]),
        meta(2, 2, 200, Flags::empty(), &[]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &all).unwrap();
    let texts = |t: &str| Texts::from([("Hei \"du\"".to_owned(), t.to_owned())]);
    for id in [1, 2] {
        f.store
            .save_translation(f.acct, id, "nb", "tr", 1, &texts("Selam"))
            .unwrap();
    }
    f.store
        .save_translation(f.acct, 1, "nb", "en", 1, &texts("Hi"))
        .unwrap();

    let get = |s: &Store, id, source, target, version| {
        s.translation(f.acct, id, source, target, version).unwrap()
    };
    assert_eq!(get(&f.store, 1, "nb", "tr", 1), Some(texts("Selam")));
    assert_eq!(get(&f.store, 1, "nb", "en", 1), Some(texts("Hi")));
    assert_eq!(get(&f.store, 1, "da", "tr", 1), None, "another source");
    assert_eq!(get(&f.store, 1, "nb", "tr", 2), None, "another version");

    f.store
        .save_translation(f.acct, 1, "nb", "tr", 2, &texts("Merhaba"))
        .unwrap();
    assert_eq!(get(&f.store, 1, "nb", "tr", 2), Some(texts("Merhaba")));
    assert_eq!(get(&f.store, 1, "nb", "tr", 1), None, "replaced");

    f.store.remove_uids(f.acct, f.all_mail, &[1]).unwrap();
    assert_eq!(get(&f.store, 1, "nb", "tr", 2), None);
    assert_eq!(get(&f.store, 2, "nb", "tr", 1), Some(texts("Selam")));
    // Deleted while it was being translated: nothing to keep, no error.
    f.store
        .save_translation(f.acct, 1, "nb", "tr", 2, &texts("Merhaba"))
        .unwrap();
    let rows: i64 = rusqlite::Connection::open(f.dir.path().join("mail.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM translations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn a_summary_is_kept_until_its_message_goes() {
    let mut f = fixture();
    let one = meta(1, 1, 100, Flags::empty(), &[]);
    f.store.upsert_messages(f.acct, f.all_mail, &[one]).unwrap();
    f.store.save_summary(f.acct, 1, 1, "Old").unwrap();
    f.store.save_summary(f.acct, 1, 2, "New").unwrap();
    assert_eq!(f.store.summary(f.acct, 1, 1).unwrap(), None);
    assert_eq!(f.store.summary(f.acct, 1, 2).unwrap(), Some("New".into()));

    f.store.remove_uids(f.acct, f.all_mail, &[1]).unwrap();
    // Deleted while it was being summarised: nothing to keep, no error.
    f.store.save_summary(f.acct, 1, 2, "Late").unwrap();
    let rows: i64 = rusqlite::Connection::open(f.dir.path().join("mail.db"))
        .unwrap()
        .query_row("SELECT count(*) FROM summaries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}
