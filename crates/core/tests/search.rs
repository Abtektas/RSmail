mod common;

use common::{fixture, meta};
use rsmail_core::search::normalize;
use rsmail_core::store::Flags;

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

mod query {
    use rsmail_core::search::{Segment, highlight, parse_query};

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
        rsmail_core::search::highlight("søknad", &rsmail_core::search::parse_query("soknad"));
    assert!(segs.iter().all(|s| !s.hit));
}
