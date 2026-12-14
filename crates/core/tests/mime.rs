use rsmail_core::mime::{self, Disposition};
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
