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
