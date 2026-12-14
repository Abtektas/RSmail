//! Gmail label names as they arrive in `X-GM-LABELS`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;

/// Turns a raw `X-GM-LABELS` item into the label name we store: unescapes
/// quoted-string escapes (imap-proto leaves them in) and decodes modified
/// UTF-7. System labels keep their backslash: `\Inbox`, `\Sent`, ...
pub fn normalize_label(raw: &str) -> String {
    decode_mutf7(&unescape_quoted(raw))
}

/// Removes IMAP quoted-string escapes: `\\` to `\`, `\"` to `"`.
fn unescape_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.clone().next() {
                Some(n @ ('\\' | '"')) => {
                    out.push(n);
                    chars.next();
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Decodes IMAP modified UTF-7 (RFC 3501 5.1.3). Non-ASCII text that is
/// already UTF-8 passes through. A malformed shift sequence is kept as is.
pub fn decode_mutf7(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('-') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let encoded = &after[..end];
        if encoded.is_empty() {
            out.push('&');
        } else if let Some(text) = decode_shifted(encoded) {
            out.push_str(&text);
        } else {
            out.push_str(&rest[start..start + 1 + end + 1]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Modified base64 (`,` for `/`) of UTF-16BE.
fn decode_shifted(encoded: &str) -> Option<String> {
    let bytes = STANDARD_NO_PAD.decode(encoded.replace(',', "/")).ok()?;
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().map(|&p| u16::from_be_bytes(p)).collect();
    String::from_utf16(&units).ok()
}

/// The kind of a Gmail system label, as stored in `labels.system_kind`.
pub fn system_kind(label: &str) -> Option<&'static str> {
    Some(match label {
        "\\Inbox" => "INBOX",
        "\\Important" => "IMPORTANT",
        "\\Sent" => "SENT",
        "\\Starred" => "STARRED",
        "\\Draft" => "DRAFT",
        "\\Spam" => "SPAM",
        "\\Trash" => "TRASH",
        _ => return None,
    })
}
