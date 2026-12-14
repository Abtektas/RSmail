//! Turns parsed IMAP FETCH attributes into our types. Pure, so it is
//! tested without a server.

use crate::gmail::FlagUpdate;
use crate::gmail::labels::normalize_label;
use crate::store::{Flags, MessageMeta};
use async_imap::imap_proto::AttributeValue;
use mail_parser::MessageParser;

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
        from: h
            .and_then(|m| m.from())
            .and_then(|l| l.mailboxes().next().map(format_mailbox))
            .unwrap_or_default(),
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

/// `Name <addr>`, or just the address when there is no display name.
fn format_mailbox(m: mail_parser::Mailbox<'_>) -> String {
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
