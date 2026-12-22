//! List snippets, from a raw message to the thread row.

mod common;

use common::{fixture, meta};
use rsmail_core::blobs::BlobHash;
use rsmail_core::mime;
use rsmail_core::store::{Flags, View};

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
fn escaped_markup_in_an_html_part_is_removed_too() {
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
