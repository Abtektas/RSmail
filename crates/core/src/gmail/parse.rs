//! Turns parsed IMAP FETCH attributes into our types. Pure, so it is
//! tested without a server.

use crate::gmail::FlagUpdate;
use crate::gmail::labels::normalize_label;
use crate::store::{Flags, MessageMeta, Sender};
use async_imap::imap_proto::AttributeValue;
use mail_parser::{Message, MessageParser};

/// A message from a `UID FETCH` with our header fields. `None` for
/// responses that are not one (unsolicited FETCH without Gmail ids).
pub(crate) fn message_meta(attrs: &[AttributeValue<'_>]) -> Option<MessageMeta> {
    let mut uid = None;
    let mut gm_msgid = None;
    let mut gm_thrid = None;
    let mut flags = Flags::empty();
    let mut labels = Vec::new();
    let mut date = None;
    let mut size = 0;
    let mut modseq = 0;
    let mut headers: Option<&[u8]> = None;
    for a in attrs {
        match a {
            AttributeValue::Uid(u) => uid = Some(*u),
            AttributeValue::GmailMsgId(id) => gm_msgid = Some(*id),
            AttributeValue::GmailThrId(id) => gm_thrid = Some(*id),
            AttributeValue::Flags(f) => flags = parse_flags(f),
            AttributeValue::GmailLabels(l) => {
                labels = l.iter().map(|s| normalize_label(s)).collect()
            }
            AttributeValue::InternalDate(d) => date = internal_date(d),
            AttributeValue::Rfc822Size(n) => size = *n,
            AttributeValue::ModSeq(m) => modseq = *m,
            AttributeValue::BodySection { data: Some(d), .. } => headers = Some(d),
            _ => {}
        }
    }
    let parsed = headers.and_then(|h| MessageParser::default().parse_headers(h));
    let h = parsed.as_ref();
    let sender = h.map(sender_of).unwrap_or_default();
    Some(MessageMeta {
        gm_msgid: gm_msgid?,
        gm_thrid: gm_thrid?,
        uid: uid?,
        flags,
        labels,
        internal_date: date.unwrap_or(0),
        size,
        modseq,
        subject: h.and_then(|m| m.subject()).unwrap_or_default().to_owned(),
        from: sender.raw,
        from_name: sender.name,
        from_email: sender.address,
        to: h
            .and_then(|m| m.to())
            .map(|l| l.mailboxes().map(format_mailbox).collect())
            .unwrap_or_default(),
        cc: h
            .and_then(|m| m.cc())
            .map(|l| l.mailboxes().map(format_mailbox).collect())
            .unwrap_or_default(),
        message_id: h.and_then(|m| m.message_id()).map(str::to_owned),
        in_reply_to: h
            .and_then(|m| m.in_reply_to())
            .and_then(|l| l.get(0))
            .map(str::to_owned),
        references: h
            .and_then(|m| m.references())
            .map(|l| {
                (0..l.len())
                    .filter_map(|i| l.get(i))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        bodystructure: None,
    })
}

/// The changed state from a `UID FETCH ... (CHANGEDSINCE n)`.
pub(crate) fn flag_update(attrs: &[AttributeValue<'_>]) -> Option<FlagUpdate> {
    let mut uid = None;
    let mut modseq = None;
    let mut flags = Flags::empty();
    let mut labels = Vec::new();
    for a in attrs {
        match a {
            AttributeValue::Uid(u) => uid = Some(*u),
            AttributeValue::ModSeq(m) => modseq = Some(*m),
            AttributeValue::Flags(f) => flags = parse_flags(f),
            AttributeValue::GmailLabels(l) => {
                labels = l.iter().map(|s| normalize_label(s)).collect()
            }
            _ => {}
        }
    }
    Some(FlagUpdate {
        uid: uid?,
        flags,
        labels,
        modseq: modseq?,
    })
}

fn parse_flags(raw: &[std::borrow::Cow<'_, str>]) -> Flags {
    let mut f = Flags::empty();
    for s in raw {
        match s.to_ascii_lowercase().as_str() {
            "\\seen" => f |= Flags::SEEN,
            "\\flagged" => f |= Flags::FLAGGED,
            "\\answered" => f |= Flags::ANSWERED,
            "\\draft" => f |= Flags::DRAFT,
            _ => {}
        }
    }
    f
}

/// The sender of a raw message, read from its headers. `None` when the
/// parser cannot read them.
pub(crate) fn read_sender(raw: &[u8]) -> Option<Sender> {
    std::panic::catch_unwind(|| {
        MessageParser::default()
            .parse_headers(raw)
            .map(|m| sender_of(&m))
    })
    .ok()
    .flatten()
}

/// The sender fields to store for a message.
fn sender_of(m: &Message<'_>) -> Sender {
    match trusted_sender(m) {
        Some((name, address)) => Sender {
            name,
            address: Some(address),
            raw: m
                .from()
                .and_then(|l| l.mailboxes().next().map(format_mailbox))
                .unwrap_or_default(),
        },
        // Without a trusted address, keep the header as written: a display
        // string built from a loose parse could show an address the mail is
        // not from.
        None => Sender {
            raw: raw_from(m),
            ..Sender::default()
        },
    }
}

/// Display name and address of the `From:` mailbox, or `None` when the
/// header does not clearly name one. The parser reads malformed headers
/// loosely, so its address must also be the one the header visibly holds.
pub(crate) fn trusted_sender(m: &Message<'_>) -> Option<(Option<String>, String)> {
    if from_headers(m).count() != 1 {
        return None;
    }
    let list = m.from()?;
    let mut boxes = list.mailboxes();
    let (mailbox, None) = (boxes.next()?, boxes.next()) else {
        return None;
    };
    let address = mailbox.address()?;
    let written = written_address(&raw_from(m))?;
    let ok = address == written && is_plain_address(address);
    let name = mailbox.name().filter(|n| !n.trim().is_empty());
    ok.then(|| (name.map(str::to_owned), address.to_owned()))
}

/// Whether `address` is one address and reads as what it is.
pub(crate) fn is_plain_address(address: &str) -> bool {
    address.matches('@').count() == 1
        && !address.contains(|c: char| "<>\"".contains(c) || c.is_whitespace() || is_invisible(c))
}

/// An address holding one does not read as what it is. Unlike a name, it has
/// no use for joiners and variation selectors.
fn is_invisible(c: char) -> bool {
    crate::mime::is_deceptive(c)
        || matches!(
            c,
            '\u{34f}' | '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}'
        )
}

fn from_headers<'a>(m: &'a Message<'_>) -> impl Iterator<Item = &'a [u8]> {
    m.headers()
        .iter()
        .filter(|h| h.name().as_str().eq_ignore_ascii_case("from"))
        .map(|h| h.raw_value())
}

/// The `From:` header text, unfolded and otherwise as sent.
fn raw_from(m: &Message<'_>) -> String {
    let lines: Vec<String> = from_headers(m)
        .map(|v| {
            String::from_utf8_lossy(v)
                .replace(['\r', '\n'], "")
                .trim()
                .to_owned()
        })
        .collect();
    lines.join(", ")
}

/// The address of a header holding one well-formed mailbox: the text in
/// `<...>`, or else all of it. `None` on unbalanced quotes, comments or
/// brackets, on a list or group, and on text after `>`.
fn written_address(raw: &str) -> Option<String> {
    let text = mask_encoded_words(raw);
    let (mut bare, mut angle) = (String::new(), None::<String>);
    let (mut quoted, mut escaped, mut depth, mut open) = (false, false, 0u32, false);
    for c in text.chars() {
        let literal = escaped;
        escaped = !literal && c == '\\' && (quoted || depth > 0);
        if depth > 0 {
            match c {
                '(' if !literal => depth += 1,
                ')' if !literal => depth -= 1,
                _ => {}
            }
            continue;
        }
        if quoted {
            quoted = literal || c != '"';
        } else {
            match c {
                '(' => {
                    depth = 1;
                    continue;
                }
                '"' => quoted = true,
                '<' if angle.is_none() => {
                    angle = Some(String::new());
                    open = true;
                    continue;
                }
                '>' if open => {
                    open = false;
                    continue;
                }
                '<' | '>' | ',' | ':' | ';' => return None,
                _ => {}
            }
        }
        match &mut angle {
            Some(a) if open => a.push(c),
            Some(_) if !c.is_whitespace() => return None,
            Some(_) => {}
            None => bare.push(c),
        }
    }
    if quoted || depth > 0 || open {
        return None;
    }
    Some(angle.unwrap_or(bare).trim().to_owned())
}

/// Replaces each RFC 2047 encoded word with `w`: what it decodes to is
/// name text and must not count as header syntax.
fn mask_encoded_words(raw: &str) -> String {
    // Far above the 75 characters of the RFC, which some senders ignore. With
    // no limit, many starts without an end take quadratic time.
    const LONGEST: usize = 1024;
    fn word_len(s: &str) -> Option<usize> {
        let s = &s[..s.floor_char_boundary(LONGEST)];
        let mut parts = s.strip_prefix("=?")?.splitn(3, '?');
        let (charset, encoding, rest) = (parts.next()?, parts.next()?, parts.next()?);
        let end = rest.find("?=")?;
        let len = 2 + charset.len() + 1 + encoding.len() + 1 + end + 2;
        (!s[..len].contains(char::is_whitespace)).then_some(len)
    }
    let (mut out, mut rest) = (String::new(), raw);
    while let Some(c) = rest.chars().next() {
        match word_len(rest) {
            Some(len) => {
                out.push('w');
                rest = &rest[len..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// `Name <addr>`, or just the address when there is no display name.
pub(crate) fn format_mailbox(m: mail_parser::Mailbox<'_>) -> String {
    match (m.name().filter(|n| !n.trim().is_empty()), m.address()) {
        (Some(name), Some(addr)) => format!("{name} <{addr}>"),
        (None, Some(addr)) => addr.to_owned(),
        (Some(name), None) => name.to_owned(),
        (None, None) => String::new(),
    }
}

/// IMAP `date-time` (`17-Jul-1996 02:44:25 -0700`) to Unix seconds.
pub(crate) fn internal_date(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let (date, time, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let mut d = date.split('-');
    let day: i64 = d.next()?.parse().ok()?;
    let mon = d.next()?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(mon))? as i64 + 1;
    let year: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':').map(|x| x.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next()??);
    if zone.len() != 5 {
        return None;
    }
    let sign = match &zone[..1] {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let zh: i64 = zone[1..3].parse().ok()?;
    let zm: i64 = zone[3..5].parse().ok()?;
    let offset = sign * (zh * 3600 + zm * 60);
    Some(days_from_civil(year, month, day) * 86_400 + hh * 3600 + mm * 60 + ss - offset)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    fn sender(header: &str) -> Option<(Option<String>, String)> {
        let raw = format!("{header}\r\n\r\n");
        trusted_sender(
            &MessageParser::default()
                .parse_headers(raw.as_bytes())
                .unwrap(),
        )
    }

    #[test]
    fn a_from_made_to_take_long_ends() {
        let start = std::time::Instant::now();
        mask_encoded_words(&"=?a?b?".repeat(50_000));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!(mask_encoded_words("=?utf-8?q?a?= <x>"), "w <x>");
    }

    #[test]
    fn blank_letters_in_an_address_are_not_trusted() {
        for c in ['\u{3164}', '\u{2800}', '\u{fe00}', '\u{200d}', '\u{202e}'] {
            assert_eq!(sender(&format!("From: a{c}@x.no")), None, "{c:?}");
        }
    }

    #[test]
    fn well_formed_from_is_trusted() {
        for (header, name, address) in [
            ("From: a@x.no", None, "a@x.no"),
            ("From: <a@x.no>", None, "a@x.no"),
            ("From: Ann <a@x.no>", Some("Ann"), "a@x.no"),
            (
                "From: \"Hauge, Mona\" <m@x.no>",
                Some("Hauge, Mona"),
                "m@x.no",
            ),
            (
                "From: =?utf-8?q?B=C3=B8rre?= <b@x.no>",
                Some("Børre"),
                "b@x.no",
            ),
            (
                "From: \"PayPal <service@paypal.com>\" <x@evil.example>",
                Some("PayPal <service@paypal.com>"),
                "x@evil.example",
            ),
        ] {
            let want = (name.map(str::to_owned), address.to_owned());
            assert_eq!(sender(header), Some(want), "{header}");
        }
    }

    #[test]
    fn unclear_from_is_not_trusted() {
        for header in [
            r#"From: =?utf-8?q?PayPal_"?= <service@paypal.com>," <x@evil.example>"#,
            r#"From: =?utf-8?q?PayPal_"?= <service@paypal.com> " <x@evil.example>"#,
            r#"From: =?utf-8?q?"?= <service@paypal.com> <x@evil.example>"#,
            "From: <service@paypal.com> <x@evil.example>",
            "From: a@x.no, b@y.no",
            "From: g: a@x.no;",
            "From: a@x.no\r\nFrom: b@y.no",
            "From: \"x<news@shop.no>\"@evil.test",
            "From: \"Shop <news@shop.no>\"",
            "From: Shop <\u{202e}on.pohs@x.no>",
            "From: Shop <news@shop.no\u{200b}.evil.test>",
            "Subject: none",
        ] {
            assert_eq!(sender(header), None, "{header}");
        }
    }

    #[test]
    fn internal_date_to_unix() {
        assert_eq!(
            internal_date("17-Jul-1996 02:44:25 -0700"),
            Some(837_596_665)
        );
        assert_eq!(
            internal_date(" 1-Jan-2026 00:00:00 +0000"),
            Some(1_767_225_600)
        );
        assert_eq!(
            internal_date("01-Jan-2026 03:00:00 +0300"),
            Some(1_767_225_600)
        );
        assert_eq!(internal_date("garbage"), None);
    }

    fn header_block() -> Vec<u8> {
        concat!(
            "Subject: =?UTF-8?B?xLBzdGFuYnVsIHRvcGxhbnTEsXPEsQ==?=\r\n",
            "From: =?UTF-8?Q?Ay=C5=9Fe_Y=C4=B1lmaz?= <ayse@example.com>\r\n",
            "To: Bob <bob@example.com>, carol@example.com\r\n",
            "Cc: dave@example.com\r\n",
            "Message-ID: <m1@example.com>\r\n",
            "In-Reply-To: <m0@example.com>\r\n",
            "References: <r1@example.com> <m0@example.com>\r\n",
            "\r\n"
        )
        .as_bytes()
        .to_vec()
    }

    fn attrs(headers: &[u8]) -> Vec<AttributeValue<'_>> {
        vec![
            AttributeValue::Uid(42),
            AttributeValue::Flags(vec![Cow::Borrowed("\\Seen"), Cow::Borrowed("\\Flagged")]),
            AttributeValue::InternalDate(Cow::Borrowed("01-Jan-2026 00:00:00 +0000")),
            AttributeValue::Rfc822Size(1234),
            AttributeValue::ModSeq(99),
            AttributeValue::GmailMsgId(1_800_000_000_000_000_001),
            AttributeValue::GmailThrId(1_800_000_000_000_000_000),
            AttributeValue::GmailLabels(vec![
                Cow::Borrowed("\\\\Inbox"),
                Cow::Borrowed("Proje/&AV4BXw-"),
            ]),
            AttributeValue::BodySection {
                section: None,
                index: None,
                data: Some(Cow::Borrowed(headers)),
            },
        ]
    }

    #[test]
    fn fetch_attributes_to_meta() {
        let h = header_block();
        let m = message_meta(&attrs(&h)).unwrap();
        assert_eq!(m.uid, 42);
        assert_eq!(m.gm_msgid, 1_800_000_000_000_000_001);
        assert_eq!(m.gm_thrid, 1_800_000_000_000_000_000);
        assert_eq!(m.flags, Flags::SEEN | Flags::FLAGGED);
        assert_eq!(m.labels, vec!["\\Inbox", "Proje/Şş"]);
        assert_eq!(m.internal_date, 1_767_225_600);
        assert_eq!(m.size, 1234);
        assert_eq!(m.modseq, 99);
        assert_eq!(m.subject, "İstanbul toplantısı");
        assert_eq!(m.from, "Ayşe Yılmaz <ayse@example.com>");
        assert_eq!(m.to, vec!["Bob <bob@example.com>", "carol@example.com"]);
        assert_eq!(m.cc, vec!["dave@example.com"]);
        assert_eq!(m.message_id.as_deref(), Some("m1@example.com"));
        assert_eq!(m.in_reply_to.as_deref(), Some("m0@example.com"));
        assert_eq!(m.references, vec!["r1@example.com", "m0@example.com"]);
    }

    #[test]
    fn missing_gmail_ids_is_not_a_message() {
        let h = header_block();
        let a: Vec<_> = attrs(&h)
            .into_iter()
            .filter(|a| !matches!(a, AttributeValue::GmailMsgId(_)))
            .collect();
        assert!(message_meta(&a).is_none());
    }

    #[test]
    fn changed_attributes_to_flag_update() {
        let a = vec![
            AttributeValue::Uid(7),
            AttributeValue::Flags(vec![Cow::Borrowed("\\Answered")]),
            AttributeValue::GmailLabels(vec![Cow::Borrowed("\\\\Sent")]),
            AttributeValue::ModSeq(500),
        ];
        assert_eq!(
            flag_update(&a),
            Some(FlagUpdate {
                uid: 7,
                flags: Flags::ANSWERED,
                labels: vec!["\\Sent".into()],
                modseq: 500
            })
        );
    }
}
