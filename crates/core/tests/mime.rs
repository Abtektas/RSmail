use roligmail_core::mime::{self, Disposition};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(corpus_dir().join(name)).unwrap()
}

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

#[test]
fn corpus_never_panics() {
    let mut n = 0;
    for entry in std::fs::read_dir(corpus_dir()).unwrap() {
        let path = entry.unwrap().path();
        let raw = std::fs::read(&path).unwrap();
        let p = mime::parse(&raw);
        let readable = p.text.is_some() || p.html.is_some() || !p.parts.is_empty();
        assert!(readable || !p.warnings.is_empty(), "{}", path.display());
        n += 1;
    }
    assert!(n >= 12);
    // Garbage and truncated input must not panic either.
    for raw in [
        &b""[..],
        b"\xff\xfe\x00",
        b"Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\n",
    ] {
        mime::parse(raw);
    }
}

#[test]
fn turkish_legacy_charsets_decode() {
    for name in ["iso-8859-9.eml", "windows-1254.eml"] {
        let text = mime::parse(&corpus(name)).text.unwrap();
        assert!(text.contains("ğüşıöçĞÜŞİÖÇ"), "{name}: {text:?}");
    }
}

#[test]
fn inline_cid_listed() {
    let p = mime::parse(&corpus("apple-inline-image.eml"));
    let img = p.parts.iter().find(|x| x.mime == "image/png").unwrap();
    assert_eq!(img.content_id.as_deref(), Some("img1@example.com"));
    assert_eq!(img.disposition, Disposition::Inline);
    assert!(p.html.unwrap().contains("cid:img1@example.com"));
}

#[test]
fn nested_rfc822_attachment_listed() {
    let p = mime::parse(&corpus("nested-rfc822.eml"));
    let nested: Vec<_> = p
        .parts
        .iter()
        .filter(|x| x.mime == "message/rfc822")
        .collect();
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].disposition, Disposition::Attachment);
    // The forwarded message's own body is not one of our parts.
    assert!(p.parts.iter().all(|x| x.mime != "text/plain"));
    assert!(p.text.unwrap().contains("See the forwarded message."));
}

#[test]
fn tnef_and_calendar_are_attachments() {
    let p = mime::parse(&corpus("winmail-tnef.eml"));
    assert!(
        p.parts
            .iter()
            .any(|x| x.filename.as_deref() == Some("winmail.dat"))
    );
    let p = mime::parse(&corpus("calendar-invite.eml"));
    assert!(p.parts.iter().any(|x| x.mime == "text/calendar"));
}

#[test]
fn eight_bit_headers_and_html_only() {
    let p = mime::parse(&corpus("html-only.eml"));
    assert!(p.html.is_some());
    assert!(p.text.unwrap().contains("indirim"));
}

#[test]
fn pdf_part_bytes_roundtrip() {
    // 15 MB of PDF-looking bytes, built here so the repository stays small.
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut x: u32 = 0x1234_5678;
    while pdf.len() < 15 * 1024 * 1024 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        pdf.extend_from_slice(&x.to_le_bytes());
    }
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &pdf);
    let mut raw = String::from(
        "From: a@example.com\r\nTo: b@example.org\r\nSubject: Big PDF\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"p1\"\r\n\r\n--p1\r\nContent-Type: text/plain\r\n\r\n\
         See attachment.\r\n--p1\r\nContent-Type: application/pdf; name=\"big.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"big.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n",
    );
    for line in b64.as_bytes().chunks(76) {
        raw.push_str(std::str::from_utf8(line).unwrap());
        raw.push_str("\r\n");
    }
    raw.push_str("--p1--\r\n");
    let p = mime::parse(raw.as_bytes());
    let part = p
        .parts
        .iter()
        .find(|x| x.mime == "application/pdf")
        .unwrap();
    assert_eq!(part.size, pdf.len() as u64);
    assert_eq!(part.filename.as_deref(), Some("big.pdf"));
    let bytes = mime::part_bytes(raw.as_bytes(), part.idx).unwrap();
    assert_eq!(Sha256::digest(&bytes), Sha256::digest(&pdf));
}

#[test]
fn gmail_reaction_part_is_not_an_attachment() {
    // Gmail sends an emoji reaction as one more alternative of the body.
    let p = mime::parse(&corpus("gmail-reaction.eml"));
    assert!(p.parts.is_empty(), "{:?}", p.parts);
    assert!(p.text.unwrap().contains("reacted"));
}

/// A mail from `from` whose topmost header is `auth` (Gmail's own
/// `Authentication-Results`), then `forged` headers the sender wrote.
fn with_auth(auth: &str, forged: &str) -> Vec<u8> {
    format!(
        "Authentication-Results: {auth}\r\n{forged}From: Shop <news@shop.no>\r\nSubject: Hi\r\n\r\nBody\r\n"
    )
    .into_bytes()
}

#[test]
fn sender_authenticated_by_gmail_dmarc_or_dkim() {
    let dmarc = with_auth(
        "mx.google.com;\r\n       spf=pass (google.com: domain of b@mail.shop.no designates 192.0.2.1 as permitted sender) smtp.mailfrom=b@mail.shop.no;\r\n       dmarc=pass (p=NONE sp=NONE dis=NONE) header.from=shop.no",
        "",
    );
    assert!(mime::sender_authenticated(&dmarc, "Shop <news@shop.no>"));
    assert!(mime::sender_authenticated(&dmarc, "NEWS@Shop.NO"));
    assert!(!mime::sender_authenticated(&dmarc, "x@other.no"));

    let dkim = with_auth(
        "mx.google.com;\r\n       dkim=pass header.i=@shop.no header.s=s1 header.b=\"Ab/c+dE1\"",
        "",
    );
    assert!(mime::sender_authenticated(&dkim, "news@shop.no"));
    // Signed by a parent domain of the sender.
    assert!(mime::sender_authenticated(&dkim, "news@mail.shop.no"));
    assert!(!mime::sender_authenticated(&dkim, "news@evilshop.no"));
    assert!(!mime::sender_authenticated(&dkim, "no-domain"));
}

#[test]
fn sender_not_authenticated_by_spoofed_mail() {
    let shop = "Shop <news@shop.no>";
    // No Authentication-Results at all.
    assert!(!mime::sender_authenticated(
        b"From: Shop <news@shop.no>\r\n\r\nBody\r\n",
        shop
    ));
    // Gmail failed it; the sender's own pass below is not read.
    let forged = with_auth(
        "mx.google.com; dkim=pass header.i=@evil.example header.s=s header.b=abc; dmarc=fail (p=NONE sp=NONE dis=NONE) header.from=shop.no",
        "Authentication-Results: mx.google.com; dmarc=pass header.from=shop.no\r\n",
    );
    assert!(!mime::sender_authenticated(&forged, shop));
    // Not Gmail's own result.
    let other = with_auth("mx.evil.example; dmarc=pass header.from=shop.no", "");
    assert!(!mime::sender_authenticated(&other, shop));
    // DKIM by a child domain or a lookalike is not the sender's domain.
    let child = with_auth(
        "mx.google.com; dkim=pass header.i=@x.shop.no; dkim=pass header.d=shop.no.evil.example",
        "",
    );
    assert!(!mime::sender_authenticated(&child, shop));
    // A result inside a comment does not count.
    let comment = with_auth(
        "mx.google.com; spf=pass (dmarc=pass header.from=shop.no; dkim=pass header.i=@shop.no) smtp.mailfrom=a@evil.example",
        "",
    );
    assert!(!mime::sender_authenticated(&comment, shop));
    // A quoted address echoed into a comment could close it early and
    // smuggle a result in: such a value is not trusted at all.
    let smuggled = with_auth(
        "mx.google.com; spf=pass (google.com: domain of \"x) ; dmarc=pass header.from=shop.no (y\"@evil.example designates 192.0.2.1 as permitted sender) smtp.mailfrom=\"x) ; dmarc=pass header.from=shop.no (y\"@evil.example; dmarc=fail header.from=shop.no",
        "",
    );
    assert!(!mime::sender_authenticated(&smuggled, shop));
    // A quoted pvalue outside a comment cannot add a result either.
    let quoted = with_auth(
        "mx.google.com; spf=pass smtp.mailfrom=\"a;dmarc=pass header.from=shop.no\"@evil.example",
        "",
    );
    assert!(!mime::sender_authenticated(&quoted, shop));
}

fn html_mail(html: &str) -> Vec<u8> {
    format!("From: a@example.com\r\nContent-Type: text/html\r\n\r\n{html}").into_bytes()
}

#[test]
fn html_made_to_hang_the_parser_is_shown_as_text() {
    let formats: String = (0..900).map(|i| format!("<font size={i}>")).collect();
    for html in [
        format!("Hello{}", "<div>".repeat(200_000)),
        // The end tags are in a comment, or name something else.
        format!("Hello{}", "<div><!--</div>--></b>".repeat(50_000)),
        format!("Hello{}", "<svg><desc><div>".repeat(20_000)),
        // Every paragraph repeats the open formatting elements.
        format!("Hello<p>{formats}{}", "<p>x".repeat(50_000)),
        format!("Hello{}", "<br>".repeat(300_000)),
    ] {
        let start = std::time::Instant::now();
        let p = mime::parse(&html_mail(&html));
        assert!(p.html.is_none(), "{}", &html[..40]);
        assert!(p.text.unwrap().contains("Hello"));
        assert_eq!(p.warnings, ["html too deep or too large"]);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}

#[test]
fn large_real_html_stays() {
    // A long thread, and a long table without end tags.
    let quote = "<div class=\"gmail_quote\"><blockquote><div>";
    for html in [
        format!(
            "{}a{}",
            quote.repeat(150),
            "</div></blockquote></div>".repeat(150)
        ),
        format!("<table>{}</table>", "<tr><td>a<td><p>b<p>c".repeat(10_000)),
    ] {
        let p = mime::parse(&html_mail(&html));
        assert!(p.html.is_some() && p.warnings.is_empty());
    }
}

#[test]
fn a_file_name_cannot_hide_its_ending() {
    for (sent, shown) in [
        ("Invoice_\u{202e}fdp.docm", "Invoice__fdp.docm"),
        ("a.pdf\u{3000}\u{a0}            .docm", "a.pdf .docm"),
        ("\u{200b}şubat ödeme.pdf", "_şubat ödeme.pdf"),
        ("👨\u{200d}👩.png", "👨\u{200d}👩.png"),
    ] {
        let raw = format!(
            "From: a@example.com\r\nMIME-Version: 1.0\r\nContent-Type: application/zip\r\nContent-Disposition: attachment; filename=\"{sent}\"\r\n\r\nx"
        );
        let p = mime::parse(raw.as_bytes());
        assert_eq!(p.parts[0].filename.as_deref(), Some(shown));
    }
}
