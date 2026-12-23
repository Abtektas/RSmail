use roligmail_core::gmail::labels::{decode_mutf7, normalize_label, system_kind};

#[test]
fn decodes_modified_utf7() {
    assert_eq!(decode_mutf7("&AV4BXw-"), "Şş");
    // Raw UTF-8 (UTF8=ACCEPT) passes through; "&-" is a literal "&".
    assert_eq!(decode_mutf7("İş/&AMcA5w-"), "İş/Çç");
    assert_eq!(decode_mutf7("R&-D"), "R&D");
    assert_eq!(decode_mutf7("plain"), "plain");
}

#[test]
fn malformed_mutf7_is_kept_verbatim() {
    assert_eq!(decode_mutf7("a&b"), "a&b");
    assert_eq!(decode_mutf7("&!!!-"), "&!!!-");
}

#[test]
fn unescapes_quoted_system_labels() {
    // imap-proto hands over quoted strings without unescaping (spike S8).
    assert_eq!(normalize_label("\\\\Inbox"), "\\Inbox");
    assert_eq!(normalize_label("\\Inbox"), "\\Inbox");
    assert_eq!(normalize_label("say \\\"hi\\\""), "say \"hi\"");
    assert_eq!(normalize_label("Proje/&AV4BXw-"), "Proje/Şş");
}

#[test]
fn maps_system_flags() {
    assert_eq!(system_kind("\\Inbox"), Some("INBOX"));
    assert_eq!(system_kind("\\Important"), Some("IMPORTANT"));
    assert_eq!(system_kind("\\Sent"), Some("SENT"));
    assert_eq!(system_kind("Work"), None);
}
