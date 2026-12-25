use roligmail_core::compose::DraftKind;
use roligmail_core::compose::prefill::{
    Original, QUOTE_MARK, clean_quoted, clean_with_cids, forward, on_line, prefixed, reply,
};

fn orig() -> Original {
    Original {
        gm_msgid: 7,
        from: "Ali Veli <ali@x.com>".into(),
        sender: Some("Ali Veli <ali@x.com>".into()),
        reply_to: None,
        to: vec!["burak@x.com".into(), "Can <can@x.com>".into()],
        cc: vec![
            "Burak@X.com".into(),
            "deniz@x.com".into(),
            "can@x.com".into(),
        ],
        subject: "Toplantı".into(),
        // 2026-12-14 11:15:00 UTC
        date: 1_797_246_900,
        message_id: Some("<m1@x.com>".into()),
        references: Some("<r0@x.com>".into()),
        html: Some("<p>Asıl metin</p>".into()),
        text: Some("Asıl metin".into()),
    }
}

#[test]
fn reply_targets_reply_to_then_from() {
    let d = reply(&orig(), "burak@x.com", false, 3600);
    assert_eq!(d.kind, DraftKind::Reply);
    assert_eq!(d.to, ["Ali Veli <ali@x.com>"]);
    assert!(d.cc.is_empty());
    let mut o = orig();
    o.reply_to = Some("list@x.com".into());
    assert_eq!(reply(&o, "burak@x.com", false, 0).to, ["list@x.com"]);
}

#[test]
fn unclear_sender_is_quoted_but_not_a_recipient() {
    let mut o = orig();
    o.from = "a@x.com <b@x.com>, <c@x.com>".into();
    o.sender = None;
    let d = reply(&o, "burak@x.com", false, 0);
    assert!(d.to.is_empty());
    assert!(d.html.contains("b@x.com"));
}

#[test]
fn reply_all_drops_self_case_insensitive() {
    let d = reply(&orig(), "burak@x.com", true, 0);
    assert_eq!(d.kind, DraftKind::ReplyAll);
    assert_eq!(d.to, ["Ali Veli <ali@x.com>", "Can <can@x.com>"]);
    // Self removed in any case; can@x.com already in To; deniz kept.
    assert_eq!(d.cc, ["deniz@x.com"]);
}

#[test]
fn subject_prefix_not_doubled() {
    assert_eq!(prefixed("RE: hi", "Re:"), "RE: hi");
    assert_eq!(prefixed("Fw: a", "Fwd:"), "Fw: a");
    assert_eq!(prefixed("fwd:a", "Fwd:"), "fwd:a");
    assert_eq!(prefixed("hi", "Re:"), "Re: hi");
    assert_eq!(prefixed("", "Re:"), "Re: ");
    assert_eq!(
        reply(&orig(), "burak@x.com", false, 0).subject,
        "Re: Toplantı"
    );
}

#[test]
fn reply_sets_threading_headers() {
    let d = reply(&orig(), "burak@x.com", false, 0);
    assert_eq!(d.in_reply_to.as_deref(), Some("<m1@x.com>"));
    assert_eq!(d.references.as_deref(), Some("<r0@x.com> <m1@x.com>"));
    let mut o = orig();
    o.references = None;
    assert_eq!(
        reply(&o, "b@x.com", false, 0).references.as_deref(),
        Some("<m1@x.com>")
    );
}

#[test]
fn quote_wraps_original() {
    let d = reply(&orig(), "burak@x.com", false, 3600);
    let line = on_line(&orig(), 3600);
    assert_eq!(
        line,
        "On Mon, 14 Dec 2026 at 12:15, Ali Veli <ali@x.com> wrote:"
    );
    assert!(
        d.html
            .contains("On Mon, 14 Dec 2026 at 12:15, Ali Veli &lt;ali@x.com&gt; wrote:")
    );
    assert!(d.html.contains("<blockquote"));
    assert!(d.html.contains("<p>Asıl metin</p>"));
    assert!(d.html.starts_with("<p></p>"), "cursor goes above the quote");
}

#[test]
fn forward_has_header_block() {
    let d = forward(&orig(), 0);
    assert_eq!(d.kind, DraftKind::Forward);
    assert_eq!(d.subject, "Fwd: Toplantı");
    assert!(d.to.is_empty() && d.cc.is_empty());
    assert_eq!(d.forward_of, Some(7));
    assert!(d.in_reply_to.is_none());
    for s in [
        "---------- Forwarded message ---------",
        "From: Ali Veli &lt;ali@x.com&gt;",
        "Date: Mon, 14 Dec 2026 at 11:15",
        "Subject: Toplantı",
        "To: burak@x.com, Can &lt;can@x.com&gt;",
        "<p>Asıl metin</p>",
    ] {
        assert!(d.html.contains(s), "missing {s:?} in {}", d.html);
    }
}

#[test]
fn quote_falls_back_to_escaped_text() {
    let mut o = orig();
    o.html = None;
    o.text = Some("a < b\nikinci".into());
    let d = reply(&o, "burak@x.com", false, 0);
    assert!(d.html.contains("a &lt; b<br>ikinci"));
}

#[test]
fn reply_to_own_message_goes_to_its_recipients() {
    let mut o = orig();
    o.from = "Burak <BURAK@x.com>".into();
    o.sender = Some(o.from.clone());
    let d = reply(&o, "burak@x.com", false, 0);
    assert_eq!(d.to, ["Can <can@x.com>"], "own address never a recipient");
    let d = reply(&o, "burak@x.com", true, 0);
    assert_eq!(d.to, ["Can <can@x.com>"]);
    assert_eq!(d.cc, ["deniz@x.com"]);
}

#[test]
fn quote_is_marked_for_reopening() {
    let d = reply(&orig(), "burak@x.com", false, 0);
    assert!(d.html.starts_with(&format!("<p></p>{QUOTE_MARK}")));
    let f = forward(&orig(), 0);
    assert!(f.html.starts_with(&format!("<p></p>{QUOTE_MARK}")));
}

#[test]
fn reply_to_note_to_self_goes_to_me() {
    let mut o = orig();
    o.from = "Burak <burak@x.com>".into();
    o.sender = Some(o.from.clone());
    o.to = vec!["Burak <BURAK@x.com>".into()];
    o.cc = vec![];
    let d = reply(&o, "burak@x.com", false, 0);
    assert_eq!(d.to, ["Burak <burak@x.com>"], "as in Gmail: back to me");
    assert_eq!(
        reply(&o, "burak@x.com", true, 0).to,
        ["Burak <burak@x.com>"]
    );
}

#[test]
fn another_spelling_of_my_gmail_address_is_still_me() {
    let mut o = orig();
    o.to = vec!["Me <first.last@gmail.com>".into(), "can@x.com".into()];
    o.cc = vec!["firstlast@googlemail.com".into(), "f.irst@x.com".into()];
    let d = reply(&o, "firstlast@gmail.com", true, 0);
    assert_eq!(d.to, ["Ali Veli <ali@x.com>", "can@x.com"]);
    // Only Gmail ignores dots.
    assert_eq!(d.cc, ["f.irst@x.com"]);
    o.sender = Some("Me <first.last@gmail.com>".into());
    assert_eq!(reply(&o, "firstlast@gmail.com", false, 0).to, ["can@x.com"]);
}

#[test]
fn a_quoted_mail_keeps_its_look() {
    let html = "<style>p{color:red}</style><table bgcolor=\"#500A78\" class=\"c\" id=\"i\"><tr>\
        <td align=\"center\" style=\"background-color:#500A78;padding:8px;color:#fff\">\
        <font color=\"#ffffff\">Hi</font></td></tr></table>";
    for clean in [clean_quoted(html), clean_with_cids(html).0] {
        for kept in [
            "bgcolor=\"#500A78\"",
            "background-color:#500A78",
            "padding:8px",
            "color:#fff",
            "align=\"center\"",
            "<font color=\"#ffffff\">",
        ] {
            assert!(clean.contains(kept), "missing {kept:?} in {clean}");
        }
        for gone in ["<style", "color:red", "class=", "id="] {
            assert!(!clean.contains(gone), "{gone:?} in {clean}");
        }
    }
}

#[test]
fn the_title_of_a_page_is_not_quoted() {
    let html = "<head><title>Issue 3</title></head><p>text</p>";
    for clean in [clean_quoted(html), clean_with_cids(html).0] {
        assert_eq!(clean, "<p>text</p>");
    }
}

#[test]
fn the_content_of_noscript_is_quoted_as_content() {
    let html = "<p>a</p><noscript><b>shown</b><script>alert(1)</script></noscript>";
    for clean in [clean_quoted(html), clean_with_cids(html).0] {
        assert_eq!(clean, "<p>a</p><b>shown</b>");
    }
}

#[test]
fn a_quoted_mail_loads_nothing_and_stays_in_its_place() {
    for css in [
        "background:url(https://x.com/a.png)",
        "background:u\\72l(https://x.com/a.png)",
        "background-image:url(//x.com/a.png)",
        "position:absolute;top:0",
        "POSITION:fixed",
        "transform:translateY(-90px)",
        "margin:-90px 0 0",
        "margin-top:-90px",
        "Margin-Top : calc(0px - 90px)",
        "margin-top:/*;*/-90px",
        "@x {} margin-top:-90px",
        "color:red;;margin-top:\n-90px",
        "m\\61rgin-top:-90px",
    ] {
        let html = format!("<div style=\"{css}\">x</div><p background=\"https://x.com/b\">y</p>");
        for clean in [clean_quoted(&html), clean_with_cids(&html).0] {
            let l = clean.to_ascii_lowercase();
            for bad in ["x.com", "position", "transform", "90px"] {
                assert!(!l.contains(bad), "{css}: {clean}");
            }
        }
    }
    let kept = clean_quoted("<p style=\"margin:0 0 8px;font-family:sans-serif\">x</p>");
    assert!(kept.contains("margin:0 0 8px"), "{kept}");
    assert!(kept.contains("font-family:sans-serif"), "{kept}");
}

#[test]
fn text_stays_readable_without_its_background_picture() {
    let white = "<p style=\"color:#fff;font-size:20px\">Hi</p>";
    for lost in [
        "style=\"background:url(https://x.com/a.png)\"",
        "style=\"background-image:url(https://x.com/a.png)\"",
        "background=\"https://x.com/a.png\"",
    ] {
        let clean = clean_quoted(&format!("<table><tr><td {lost}>{white}</td></tr></table>"));
        assert!(!clean.contains("#fff"), "{lost}: {clean}");
        assert!(clean.contains("font-size:20px"), "{lost}: {clean}");
    }
    for kept in [
        "background:#123 url(https://x.com/a.png)",
        "background-color:navy;background-image:url(https://x.com/a.png)",
        "background-image:linear-gradient(#111,#222)",
    ] {
        let clean = clean_quoted(&format!("<div style=\"{kept}\">{white}</div>"));
        assert!(clean.contains("color:#fff"), "{kept}: {clean}");
        assert!(!clean.contains("x.com"), "{kept}: {clean}");
    }
}
