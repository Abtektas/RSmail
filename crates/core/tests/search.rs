mod common;

use common::{fixture, meta};
use roligmail_core::search::{normalize, parse_query};
use roligmail_core::store::Flags;

#[test]
fn normalize_folds_turkish_i() {
    assert_eq!(normalize("İSTANBUL Işık"), "istanbul işik");
}

#[test]
fn turkish_case_and_dotless_i_match() {
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 1, 1, Flags::empty(), &[])])
        .unwrap();
    f.store
        .set_body_text(f.acct, 1, "İstanbul'da Işık")
        .unwrap();
    for q in ["istanbul", "ISTANBUL", "İSTANBUL", "isik", "IŞIK"] {
        assert_eq!(f.store.search(f.acct, q, 10).unwrap(), vec![1], "query {q}");
    }
}

#[test]
fn english_i_unaffected() {
    let mut f = fixture();
    let mut m = meta(1, 1, 1, Flags::empty(), &[]);
    m.subject = "INBOX zero".into();
    f.store.upsert_messages(f.acct, f.all_mail, &[m]).unwrap();
    assert_eq!(f.store.search(f.acct, "inbox", 10).unwrap(), vec![1]);
}

#[test]
fn query_syntax_is_not_interpreted() {
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 1, 1, Flags::empty(), &[])])
        .unwrap();
    // Quotes, parentheses and operators must not cause an FTS syntax error.
    assert!(f.store.search(f.acct, "\"subject( OR NEAR", 10).is_ok());
}

#[test]
fn spam_and_trash_are_left_out_unless_the_query_names_them() {
    let mut f = fixture();
    let junk = f.store.ensure_special_folder(f.acct, "\\Junk").unwrap();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    // Mail 3 is in the thread of mail 2, and newer.
    for (id, thread, folder) in [(1, 1, junk), (2, 2, f.all_mail), (3, 2, trash)] {
        let mut m = meta(id, thread, id as i64, Flags::empty(), &[]);
        m.subject = "offer".into();
        f.store.upsert_messages(f.acct, folder, &[m]).unwrap();
        f.store
            .mark_attachments_for_uids(folder, &[id as u32])
            .unwrap();
    }
    for text in ["offer", "has:attachment"] {
        let found = |place: &str| {
            let q = parse_query(&format!("{place} {text}"));
            let mut ids: Vec<u64> = f
                .store
                .search_local(f.acct, &q, 10)
                .unwrap()
                .iter()
                .map(|h| h.gm_msgid)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(found(""), [2], "{text}");
        assert_eq!(found("in:spam"), [1], "{text}");
        assert_eq!(found("IN:Trash"), [3], "{text}");
        assert_eq!(found("in:anywhere").len(), 2, "one hit per thread: {text}");
    }
    let all_trash = f.store.search_local(f.acct, &parse_query("in:trash"), 10);
    assert_eq!(all_trash.unwrap().len(), 1);
    assert!(parse_query("in:inbox offer").server_only);
}

mod query {
    use roligmail_core::search::{Segment, highlight, parse_query};

    fn hits(segs: &[Segment]) -> Vec<&str> {
        segs.iter()
            .filter(|s| s.hit)
            .map(|s| s.text.as_str())
            .collect()
    }

    #[test]
    fn parses_operators() {
        let q = parse_query(r#"northwind "application received" from:careers has:attachment"#);
        assert_eq!(q.words, vec!["northwind"]);
        assert_eq!(q.phrases, vec![vec!["application", "received"]]);
        assert_eq!(q.from, vec!["careers"]);
        assert!(q.has_attachment);
        assert!(!q.server_only);
    }

    #[test]
    fn unknown_operator_goes_to_server() {
        assert!(parse_query("older_than:1y faktura").server_only);
        assert!(!parse_query("re:meeting").server_only);
    }

    #[test]
    fn fts_quotes_everything() {
        let fts = parse_query("a\"b OR c from:x").fts().unwrap();
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE VIRTUAL TABLE f USING fts5(subject, from_addr, to_addrs, body_text);",
        )
        .unwrap();
        let n: i64 = db
            .query_row("SELECT count(*) FROM f WHERE f MATCH ?1", [&fts], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 0);
        assert!(parse_query("   ").fts().is_none());
        assert!(parse_query("   ").is_empty());
    }

    #[test]
    fn highlight_folds_like_index() {
        let text = "İSTANBUL Şubat søknad, nothing else";
        let segs = highlight(text, &parse_query("istanbul subat søknad"));
        assert_eq!(hits(&segs), vec!["İSTANBUL", "Şubat", "søknad"]);
        assert_eq!(
            segs.iter().map(|s| s.text.as_str()).collect::<String>(),
            text
        );
    }

    #[test]
    fn highlight_matches_whole_tokens_and_operator_values() {
        let segs = highlight(
            "Application received at Northwinds from careers",
            &parse_query(r#""application received" northwind from:careers"#),
        );
        assert_eq!(hits(&segs), vec!["Application received", "careers"]);
    }

    #[test]
    fn highlight_without_hits_is_one_segment() {
        let segs = highlight("plain text", &parse_query("zzz"));
        assert_eq!(segs.len(), 1);
        assert!(!segs[0].hit);
    }
}

#[test]
fn folded_query_matches_index_for_nordic_and_turkish() {
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 1, 1, Flags::empty(), &[])])
        .unwrap();
    f.store
        .set_body_text(f.acct, 1, "Søknaden er mottatt på Ærøskøbing, Şubat çiçek")
        .unwrap();
    for q in ["søknaden", "SØKNADEN", "pa", "subat", "cicek", "mottatt"] {
        assert_eq!(f.store.search(f.acct, q, 10).unwrap(), vec![1], "query {q}");
    }
}

#[test]
fn highlight_agrees_with_index_on_slashed_o() {
    // SQLite's tokenizer keeps `ø`: "soknad" finds nothing, so it must not
    // be highlighted either.
    let segs =
        roligmail_core::search::highlight("søknad", &roligmail_core::search::parse_query("soknad"));
    assert!(segs.iter().all(|s| !s.hit));
}

#[test]
fn local_hits_group_by_thread() {
    use roligmail_core::search::parse_query;
    let mut f = fixture();
    let metas = [
        meta(1, 7, 100, Flags::empty(), &[]),
        meta(2, 7, 200, Flags::empty(), &[]),
        meta(3, 8, 300, Flags::empty(), &[]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    for id in 1..=3 {
        f.store
            .set_body_text(f.acct, id, "northwind application")
            .unwrap();
    }
    let hits = f
        .store
        .search_local(f.acct, &parse_query("northwind"), 10)
        .unwrap();
    let mut thr: Vec<u64> = hits.iter().map(|h| h.thrid).collect();
    thr.sort();
    assert_eq!(thr, vec![7, 8]);
}

#[test]
fn has_attachment_filters() {
    use roligmail_core::search::parse_query;
    let mut f = fixture();
    let metas = [
        meta(1, 1, 100, Flags::empty(), &[]),
        meta(2, 2, 200, Flags::empty(), &[]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    f.store.set_body_text(f.acct, 1, "invoice").unwrap();
    let parsed = roligmail_core::mime::ParsedMessage {
        text: Some("invoice".into()),
        html: None,
        parts: vec![roligmail_core::mime::PartInfo {
            idx: 1,
            mime: "application/pdf".into(),
            filename: Some("a.pdf".into()),
            size: 10,
            content_id: None,
            disposition: roligmail_core::mime::Disposition::Attachment,
        }],
        warnings: vec![],
    };
    f.store
        .store_body(
            f.acct,
            2,
            &roligmail_core::blobs::BlobHash("00".into()),
            1,
            &parsed,
        )
        .unwrap();
    let ids = |q: &str| -> Vec<u64> {
        f.store
            .search_local(f.acct, &parse_query(q), 10)
            .unwrap()
            .iter()
            .map(|h| h.gm_msgid)
            .collect()
    };
    assert_eq!(ids("invoice has:attachment"), vec![2]);
    assert_eq!(ids("has:attachment"), vec![2]);
}

#[test]
fn is_unread_and_is_starred_filter() {
    use roligmail_core::search::parse_query;
    let mut f = fixture();
    let both = Flags::SEEN | Flags::FLAGGED;
    let metas = [
        meta(1, 1, 100, Flags::empty(), &[]),
        // A thread with one starred and one unread message.
        meta(2, 2, 200, both, &["\\Starred"]),
        meta(3, 2, 300, Flags::empty(), &[]),
        meta(4, 3, 400, Flags::FLAGGED, &["\\Starred"]),
        meta(5, 4, 500, Flags::SEEN, &[]),
    ];
    f.store.upsert_messages(f.acct, f.all_mail, &metas).unwrap();
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    let gone = [meta(6, 6, 600, Flags::FLAGGED, &[])];
    f.store.upsert_messages(f.acct, trash, &gone).unwrap();
    for id in [1, 2, 4, 5, 6] {
        f.store.set_body_text(f.acct, id, "invoice").unwrap();
    }
    let ids = |q: &str| -> Vec<u64> {
        let q = parse_query(q);
        assert!(!q.server_only);
        let mut ids: Vec<u64> = f
            .store
            .search_local(f.acct, &q, 10)
            .unwrap()
            .iter()
            .map(|h| h.gm_msgid)
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(ids("is:unread"), [1, 3, 4]);
    assert_eq!(ids("IS:Starred"), [2, 4]);
    assert_eq!(ids("is:starred is:unread"), [4]);
    assert_eq!(ids("invoice is:unread"), [1, 4]);
    assert_eq!(ids("invoice is:starred"), [2, 4]);
    assert_eq!(ids("is:starred in:trash"), [6]);
    assert!(parse_query("is:important").server_only);
}

#[test]
fn markup_in_a_plain_part_is_not_indexed() {
    use roligmail_core::mime;
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 1, 1, Flags::empty(), &[])])
        .unwrap();
    let raw = "Subject: s\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
        <p style=\"color:red\">S&oslash;knaden er <strong>mottatt</strong> <a href=\"x>her</a> i dag, \
        skriv til <post@example.com>&nbsp;</p>";
    f.store
        .store_body(
            f.acct,
            1,
            &roligmail_core::blobs::BlobHash("00".into()),
            1,
            &mime::parse(raw.as_bytes()),
        )
        .unwrap();
    let found = |q: &str| !f.store.search(f.acct, q, 10).unwrap().is_empty();
    for q in ["strong", "style", "color", "href", "nbsp", "oslash"] {
        assert!(!found(q), "query {q}");
    }
    for q in ["søknaden", "\"er mottatt her\"", "dag", "post@example.com"] {
        assert!(found(q), "query {q}");
    }
}

#[test]
fn code_quoted_in_a_plain_mail_is_found() {
    use roligmail_core::mime;
    let mut f = fixture();
    f.store
        .upsert_messages(f.acct, f.all_mail, &[meta(1, 1, 1, Flags::empty(), &[])])
        .unwrap();
    let raw = b"Subject: s\r\n\r\nUse Vec<String> and #include <stdio.h>, then in <head> put \
        <script>launch(1)</script> if a<limit && b>floor.\r\n";
    f.store
        .store_body(
            f.acct,
            1,
            &roligmail_core::blobs::BlobHash("00".into()),
            1,
            &mime::parse(raw),
        )
        .unwrap();
    for q in ["string", "stdio.h", "launch", "limit", "floor"] {
        assert_eq!(f.store.search(f.acct, q, 10).unwrap(), [1], "query {q}");
    }
}
