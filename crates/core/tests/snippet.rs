//! List snippets, from a raw message to the thread row.

mod common;

use common::{fixture, meta};
use roligmail_core::CoreError;
use roligmail_core::blobs::{BlobHash, BlobStore};
use roligmail_core::events::{CoreEvent, EventBus};
use roligmail_core::mime;
use roligmail_core::repair::rebuild_body_text;
use roligmail_core::service::MailService;
use roligmail_core::store::{Flags, Store, View};
use roligmail_core::testing::FakeImap;
use std::time::Duration;

/// The snippet shown for a message with this body in a part of this type.
fn snippet_of(content_type: &str, body: &str) -> String {
    let raw = format!(
        "Subject: s\r\nMIME-Version: 1.0\r\nContent-Type: {content_type}; charset=utf-8\r\n\r\n{body}\r\n"
    );
    let mut f = fixture();
    let m = meta(1, 1, 100, Flags::empty(), &["\\Inbox"]);
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    f.store
        .store_body(
            f.acct,
            1,
            &BlobHash("00".into()),
            raw.len() as u64,
            &mime::parse(raw.as_bytes()),
        )
        .unwrap();
    let threads = f.store.list_threads(f.acct, View::All, None, 10).unwrap();
    threads[0].snippet.clone().unwrap()
}

fn plain(body: &str) -> String {
    snippet_of("text/plain", body)
}

#[test]
fn tags_in_a_plain_part_are_removed() {
    assert_eq!(
        plain("Your <strong>order</strong> has<br/>shipped.<p class=\"x\">Thanks</p>"),
        "Your order has shipped. Thanks"
    );
    assert_eq!(plain("<B>Bold</B> <o:p></o:p>text"), "Bold text");
}

#[test]
fn an_unclosed_quote_in_a_tag_hides_no_text() {
    for tag in ["<a href=\"https://example.com>", "<a href='x title=\"y\">"] {
        assert_eq!(
            plain(&format!("Hi {tag}link</a> and the \"last\" <b>words</b>")),
            "Hi link and the \"last\" words"
        );
    }
    assert_eq!(plain("A <img alt=\"a > b\" src='x'>picture"), "A picture");
}

#[test]
fn an_element_that_is_never_closed_hides_no_text() {
    for tag in ["head", "style", "script", "template"] {
        assert_eq!(
            plain(&format!("<html><{tag}><body>Hello there</body></html>")),
            "Hello there",
            "{tag}"
        );
    }
    assert_eq!(
        plain("Start with <!-- and go on"),
        "Start with <!-- and go on"
    );
}

#[test]
fn quoted_code_keeps_its_content() {
    assert_eq!(
        plain("Put <script>start(1)</script> before Vec<String> in it"),
        "Put start(1) before Vec<String> in it"
    );
}

#[test]
fn a_whole_document_in_a_plain_part_is_reduced_to_its_text() {
    let body = "<!DOCTYPE html>\n<html><head><title>T</title><style>p { color: red }</style></head>\n\
                <body><!-- note --><table><tr><td>Hello</td><td>there</td></tr></table></body></html>";
    assert_eq!(plain(body), "Hello there");
}

#[test]
fn angle_brackets_that_are_not_markup_stay() {
    for text in [
        "From: Test User <user@example.com> wrote:",
        "See <https://example.com/a?x=1&y=2> and <mailto:a@example.com>",
        "Ask <a@example.com> or <b.c@example.com>",
        "if a < b and c > d, then x<y",
        "I <3 this, press <Enter>",
        "an unfinished <p and a lone <b",
    ] {
        assert_eq!(plain(text), text);
    }
}

#[test]
fn entities_are_decoded() {
    assert_eq!(
        plain("Fish &amp; chips&nbsp;&#233;t&#xE9; &lt;3 AT&T"),
        "Fish & chips été <3 AT&T"
    );
    // Padding that mailers put after the preview text.
    assert_eq!(
        plain("Sale &zwnj;&nbsp;&zwnj;&nbsp;&#847; today"),
        "Sale today"
    );
}

#[test]
fn escaped_markup_is_removed_too() {
    assert_eq!(plain("&lt;strong&gt;Hi&lt;/strong&gt; there"), "Hi there");
    assert_eq!(
        snippet_of("text/html", "<p>&lt;strong&gt;Hi&lt;/strong&gt; there</p>"),
        "Hi there"
    );
}

#[test]
fn a_tag_across_the_limit_leaves_no_piece_behind() {
    let body = format!(
        "{}<a href=\"https://example.com/long\">link</a> end",
        "x".repeat(195)
    );
    assert_eq!(plain(&body), format!("{}link ", "x".repeat(195)));
}

const TAGGED: &[u8] =
    b"Subject: s\r\n\r\n<html><body><p>Hello <strong>there</strong></p></body></html>\r\n";

/// Stores `TAGGED` as the body of message 1, then puts back the snippet and
/// the search entry an older build would have made of it.
fn store_old_body(store: &mut Store, db: &std::path::Path, blobs: &BlobStore) {
    let hash = blobs.put(TAGGED).unwrap();
    let size = TAGGED.len() as u64;
    store
        .store_body(1, 1, &hash, size, &mime::parse(TAGGED))
        .unwrap();
    rusqlite::Connection::open(db)
        .unwrap()
        .execute("UPDATE messages SET snippet = '<html><body><p>Hel'", [])
        .unwrap();
    let text = mime::parse(TAGGED).text.unwrap();
    store.set_body_text(1, 1, &text).unwrap();
}

fn snippet_in(store: &Store) -> String {
    let threads = store.list_threads(1, View::All, None, 10).unwrap();
    threads[0].snippet.clone().unwrap()
}

#[test]
fn old_body_text_is_rebuilt_from_the_raw_message_once() {
    let mut f = fixture();
    let m = meta(1, 1, 100, Flags::empty(), &["\\Inbox"]);
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    let db = f.dir.path().join("mail.db");
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    store_old_body(&mut f.store, &db, &blobs);
    assert_eq!(f.store.search(f.acct, "strong", 10).unwrap(), [1]);
    let bus = EventBus::new();
    let mut events = bus.subscribe();

    rebuild_body_text(&mut f.store, &blobs, &bus).unwrap();
    assert_eq!(snippet_in(&f.store), "Hello there");
    assert!(f.store.search(f.acct, "strong", 10).unwrap().is_empty());
    assert_eq!(f.store.search(f.acct, "\"hello there\"", 10).unwrap(), [1]);
    assert_eq!(f.store.search(f.acct, "subject:subject", 10).unwrap(), [1]);
    assert!(matches!(events.try_recv(), Ok(CoreEvent::ThreadsChanged(ids)) if ids == [1]));

    store_old_body(&mut f.store, &db, &blobs);
    rebuild_body_text(&mut f.store, &blobs, &bus).unwrap();
    assert_eq!(snippet_in(&f.store), "<html><body><p>Hel");
}

#[test]
fn a_database_with_repaired_snippets_still_gets_its_index_repaired() {
    let mut f = fixture();
    let m = meta(1, 1, 100, Flags::empty(), &["\\Inbox"]);
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    store_old_body(&mut f.store, &f.dir.path().join("mail.db"), &blobs);
    // The mark of the build that repaired snippets only.
    f.store.kv_set("snippets_rebuilt", "1").unwrap();

    rebuild_body_text(&mut f.store, &blobs, &EventBus::new()).unwrap();
    assert_eq!(snippet_in(&f.store), "Hello there");
    assert!(f.store.search(f.acct, "strong", 10).unwrap().is_empty());
}

#[test]
fn a_repair_that_was_cut_off_starts_over() {
    let mut f = fixture();
    // More than one transaction, so that some are done when the run stops.
    let last = 50;
    let metas: Vec<_> = (1..=last)
        .map(|i| meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]))
        .collect();
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let hash = blobs.put(TAGGED).unwrap();
    let parsed = mime::parse(TAGGED);
    let text = parsed.text.clone().unwrap();
    for i in 1..=last {
        f.store
            .store_body(f.acct, i, &hash, TAGGED.len() as u64, &parsed)
            .unwrap();
        f.store.set_body_text(f.acct, i, &text).unwrap();
    }
    let db = rusqlite::Connection::open(f.dir.path().join("mail.db")).unwrap();
    db.execute("UPDATE messages SET snippet = '<p>Hel'", [])
        .unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER stop BEFORE UPDATE OF snippet ON messages
         WHEN old.gm_msgid = {last} BEGIN SELECT RAISE(ABORT, 'stop'); END"
    ))
    .unwrap();
    let tagged = |store: &Store| store.search(1, "strong", 1000).unwrap().len();

    rebuild_body_text(&mut f.store, &blobs, &EventBus::new()).unwrap_err();
    let left = tagged(&f.store);
    assert!(left > 0 && left < last as usize, "{left} left");

    db.execute_batch("DROP TRIGGER stop").unwrap();
    rebuild_body_text(&mut f.store, &blobs, &EventBus::new()).unwrap();
    assert_eq!(tagged(&f.store), 0);
    assert_eq!(snippet_in(&f.store), "Hello there");
    assert_eq!(
        f.store.search(1, "hello", 1000).unwrap().len(),
        last as usize
    );
}

#[test]
fn a_missing_blob_keeps_the_old_snippet() {
    let mut f = fixture();
    let m = meta(1, 1, 100, Flags::empty(), &["\\Inbox"]);
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    let db = f.dir.path().join("mail.db");
    store_old_body(
        &mut f.store,
        &db,
        &BlobStore::new(f.dir.path().join("blobs")),
    );

    let elsewhere = BlobStore::new(f.dir.path().join("empty"));
    rebuild_body_text(&mut f.store, &elsewhere, &EventBus::new()).unwrap();
    assert_eq!(snippet_in(&f.store), "<html><body><p>Hel");
}

#[tokio::test]
async fn starting_the_sync_repairs_old_snippets() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeImap::new();
    fake.add(meta(1, 1, 1, Flags::empty(), &["\\Inbox"]));
    fake.set_raw(1, TAGGED.to_vec());
    let shared = fake.clone();
    let svc = MailService::with_connector(dir.path(), "user@example.com", move || {
        let c = shared.clone();
        async move { Ok::<_, CoreError>(c) }
    })
    .unwrap();
    svc.sync_once().await.unwrap();
    let db = dir.path().join("mail.db");
    let mut store = Store::open(&db).unwrap();
    store_old_body(&mut store, &db, &BlobStore::new(dir.path().join("blobs")));

    let handle = svc.start_sync().unwrap();
    for _ in 0..200 {
        if snippet_in(&store) == "Hello there" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(snippet_in(&store), "Hello there");
    handle.shutdown().await;
}
