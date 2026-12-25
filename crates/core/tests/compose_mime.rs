use mail_parser::MessageParser;
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobStore;
use roligmail_core::compose::mime::{ComposeError, MAX_SEND_BYTES, build};
use roligmail_core::compose::{AttachmentRef, Draft, DraftKind};
use roligmail_core::mime::{Disposition, parse};

fn draft() -> Draft {
    Draft {
        id: None,
        kind: DraftKind::New,
        to: vec!["Şükrü Ölmez <sukru@example.com>".into()],
        cc: vec!["cem@example.com".into()],
        bcc: vec!["gizli@example.com".into(), "CEM@example.com".into()],
        subject: "Toplantı özeti".into(),
        html: "<p>Merhaba <b>dünya</b></p>".into(),
        text: String::new(),
        in_reply_to: None,
        references: None,
        forward_of: None,
        attachments: Vec::new(),
        updated_at: 0,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    }
}

fn blobs() -> (tempfile::TempDir, BlobStore) {
    let dir = tempfile::tempdir().unwrap();
    let b = BlobStore::new(dir.path().join("blobs"));
    (dir, b)
}

fn attach(b: &BlobStore, name: &str, mime: &str, bytes: &[u8]) -> AttachmentRef {
    AttachmentRef {
        blob: b.put(bytes).unwrap(),
        name: name.into(),
        mime: mime.into(),
        size: bytes.len() as u64,
        content_id: None,
    }
}

const FROM: &str = "burak@x.com";

#[test]
fn plain_mail_is_alternative() {
    let (_d, b) = blobs();
    let out = build(&draft(), FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    assert_eq!(m.content_type().unwrap().ctype(), "multipart");
    assert_eq!(m.content_type().unwrap().subtype(), Some("alternative"));
    assert!(m.body_html(0).unwrap().contains("dünya"));
    assert!(m.body_text(0).unwrap().contains("Merhaba"));
}

#[test]
fn attachments_make_mixed() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.attachments = vec![
        attach(&b, "rapor.pdf", "application/pdf", b"%PDF-1.4 x"),
        attach(&b, "çizim.png", "image/png", b"\x89PNG\r\n"),
    ];
    let out = build(&d, FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    assert_eq!(m.content_type().unwrap().subtype(), Some("mixed"));
    let names: Vec<_> = m
        .attachments()
        .filter_map(|a| a.attachment_name())
        .collect();
    assert_eq!(names, ["rapor.pdf", "çizim.png"]);
    let parsed = parse(&out.raw);
    let mimes: Vec<_> = parsed
        .parts
        .iter()
        .filter(|p| p.filename.is_some())
        .map(|p| p.mime.as_str())
        .collect();
    assert_eq!(mimes, ["application/pdf", "image/png"]);
}

#[test]
fn bcc_only_in_envelope() {
    let (_d, b) = blobs();
    let out = build(&draft(), FROM, &b, 0).unwrap();
    let raw = String::from_utf8_lossy(&out.raw).to_lowercase();
    assert!(!raw.contains("bcc:"), "Bcc header leaked");
    assert!(!raw.contains("gizli@"));
    assert_eq!(
        out.envelope,
        ["sukru@example.com", "cem@example.com", "gizli@example.com"]
    );
}

#[test]
fn message_id_uses_account_domain() {
    let (_d, b) = blobs();
    let out = build(&draft(), FROM, &b, 0).unwrap();
    let id = out.message_id.as_str();
    assert!(id.starts_with('<') && id.ends_with("@x.com>"), "{id}");
    let hex = &id[1..id.len() - "@x.com>".len()];
    assert_eq!(hex.len(), 32);
    assert!(hex.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    let m = MessageParser::default().parse(&out.raw).unwrap();
    assert_eq!(m.message_id(), Some(&id[1..id.len() - 1]));
    assert_ne!(
        build(&draft(), FROM, &b, 0).unwrap().message_id,
        out.message_id
    );
}

#[test]
fn utf8_subject_and_names_round_trip() {
    let (_d, b) = blobs();
    let out = build(&draft(), FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    assert_eq!(m.subject(), Some("Toplantı özeti"));
    let to = m.to().unwrap().first().unwrap();
    assert_eq!(to.name(), Some("Şükrü Ölmez"));
    assert_eq!(to.address(), Some("sukru@example.com"));
    assert_eq!(m.from().unwrap().first().unwrap().address(), Some(FROM));
}

#[test]
fn threading_headers_written() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.kind = DraftKind::Reply;
    d.in_reply_to = Some("<m1@x.com>".into());
    d.references = Some("<r0@x.com> <m1@x.com>".into());
    let out = build(&d, FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    assert_eq!(m.in_reply_to().unwrap().get(0), Some("m1@x.com"));
    let r = m.references().unwrap();
    let refs: Vec<_> = (0..r.len()).filter_map(|i| r.get(i)).collect();
    assert_eq!(refs, ["r0@x.com", "m1@x.com"]);
}

#[test]
fn too_large_is_rejected() {
    let (_d, b) = blobs();
    let mut d = draft();
    let big = vec![7u8; 19 * 1024 * 1024];
    d.attachments = vec![attach(&b, "big.bin", "application/octet-stream", &big)];
    match build(&d, FROM, &b, 0) {
        Err(CoreError::Compose(ComposeError::TooLarge { bytes })) => {
            assert!(bytes > MAX_SEND_BYTES)
        }
        other => panic!("expected TooLarge, got {:?}", other.map(|o| o.raw.len())),
    }
}

#[test]
fn no_recipients_rejected() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.to.clear();
    d.cc.clear();
    d.bcc.clear();
    assert!(matches!(
        build(&d, FROM, &b, 0),
        Err(CoreError::Compose(ComposeError::NoRecipients))
    ));
}

#[test]
fn bad_address_rejected() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.cc.push("foo@".into());
    match build(&d, FROM, &b, 0) {
        Err(CoreError::Compose(ComposeError::BadAddress(a))) => assert_eq!(a, "foo@"),
        other => panic!("expected BadAddress, got {:?}", other.map(|o| o.raw.len())),
    }
}

#[test]
fn text_part_from_html_when_empty() {
    let (_d, b) = blobs();
    let out = build(&draft(), FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    let text = m.body_text(0).unwrap();
    assert!(text.contains("Merhaba") && text.contains("dünya"));
    assert!(!text.contains("<b>"));
}

#[test]
fn text_part_has_no_emphasis_markers() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.html = "<p><b>bold</b> <strong>strong</strong> <em>em</em> \
              <a href=\"https://x.com/\">site</a></p><blockquote>old</blockquote>"
        .into();
    let out = build(&d, FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    let text = m.body_text(0).unwrap();
    assert!(text.contains("bold strong em"), "{text}");
    assert!(!text.contains('*'), "{text}");
    assert!(text.contains("https://x.com/"), "link target kept: {text}");
    assert!(text.contains("> old"), "{text}");
    assert_eq!(d.preview(14), "bold strong em");
    let table =
        "<table>".to_owned() + &"<tr><td>a".repeat(50_000) + "<tr><td>" + &"b ".repeat(5_000);
    let start = std::time::Instant::now();
    let d = Draft {
        html: table,
        ..Default::default()
    };
    assert_eq!(d.preview(3), "a a");
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn from_carries_the_display_name() {
    let (_d, b) = blobs();
    let out = build(&draft(), "Şükrü Ölmez <me@x.com>", &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    let from = m.from().unwrap().first().unwrap();
    assert_eq!(from.name(), Some("Şükrü Ölmez"));
    assert_eq!(from.address(), Some("me@x.com"));
    assert!(out.message_id.ends_with("@x.com>"), "{}", out.message_id);
}

#[test]
fn cid_images_go_in_related_and_files_in_mixed() {
    let (_d, b) = blobs();
    let mut d = draft();
    d.html = "<p>x</p><img src=\"cid:logo@x\">".into();
    let mut img = attach(&b, "logo.png", "image/png", b"PNG");
    img.content_id = Some("logo@x\r\nX-Evil: 1".into());
    d.attachments = vec![attach(&b, "a.pdf", "application/pdf", b"%PDF"), img];
    let raw = build(&d, FROM, &b, 0).unwrap().raw;
    assert!(!String::from_utf8_lossy(&raw).contains("\nX-Evil"));

    d.attachments[1].content_id = Some("logo@x".into());
    let raw = build(&d, FROM, &b, 0).unwrap().raw;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("no {s}"));
    assert!(at("multipart/mixed") < at("multipart/related"));
    assert!(at("multipart/related") < at("multipart/alternative"));
    assert!(at("image/png") < at("application/pdf"));
    let parts = parse(&raw).parts;
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].content_id.as_deref(), Some("logo@x"));
    assert_eq!(parts[0].disposition, Disposition::Inline);
    assert_eq!(parts[0].filename.as_deref(), Some("logo.png"));
    assert_eq!(parts[1].disposition, Disposition::Attachment);
}

#[test]
fn inline_image_removed_from_the_text_is_left_out() {
    let (_d, b) = blobs();
    let mut img = attach(&b, "a.png", "image/png", b"x");
    img.content_id = Some("a@x".into());
    let mut d = draft();
    d.attachments = vec![img];
    d.html = "<p><img src=\"cid:a@x\"></p>".into();
    assert_eq!(parse(&build(&d, FROM, &b, 0).unwrap().raw).parts.len(), 1);
    d.html = "<p>gone</p>".into();
    assert!(parse(&build(&d, FROM, &b, 0).unwrap().raw).parts.is_empty());
}

fn text_of(html: &str) -> String {
    let (_d, b) = blobs();
    let mut d = draft();
    d.html = html.into();
    let out = build(&d, FROM, &b, 0).unwrap();
    let m = MessageParser::default().parse(&out.raw).unwrap();
    m.body_text(0).unwrap().replace("\r\n", "\n")
}

#[test]
fn text_part_has_no_table_lines_and_whole_addresses() {
    let long = format!("talent.{}@example.com", "acquisition-".repeat(8));
    let text = text_of(&format!(
        "<p>From: Talent &lt;{long}&gt;</p><table border=\"1\"><tr><td>one</td><td>two</td></tr>\
         <tr><td>three</td><td>four</td></tr></table>"
    ));
    assert!(text.contains(&format!("<{long}>")), "{text}");
    for cell in ["one", "two", "three", "four"] {
        assert!(text.lines().any(|l| l == cell), "{cell}: {text}");
    }
    assert!(!text.contains(['─', '│', '┬', '┴', '┼']), "{text}");
}

#[test]
fn text_part_wraps_at_spaces() {
    let words = "word ".repeat(40);
    let text = text_of(&format!(
        "<p>{words}</p><blockquote><p>{words}</p></blockquote><ul><li>{words}</li></ul>"
    ));
    assert!(text.lines().all(|l| l.chars().count() <= 78), "{text}");
    assert_eq!(text.matches("word").count(), 120, "{text}");
    assert!(text.lines().filter(|l| l.starts_with("> word")).count() > 1);
    assert_eq!(text.lines().filter(|l| l.starts_with("* word")).count(), 1);
    assert!(text.lines().any(|l| l.starts_with("  word")), "{text}");
}

#[test]
fn deep_quotes_can_be_sent() {
    let deep = format!(
        "{}hello{}",
        "<blockquote>".repeat(60),
        "</blockquote>".repeat(60)
    );
    assert!(text_of(&deep).contains("hello"));
}
