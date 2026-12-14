//! MIME parsing of raw RFC 822 messages, via `mail-parser`.
//!
//! Parsing never panics and never fails outright: what cannot be read is
//! reported in `warnings`, and the raw message is always kept.

use mail_parser::{MessageParser, MessagePart, PartKind};
use std::panic::{AssertUnwindSafe, catch_unwind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Attachment,
    /// Shown in the body, e.g. an image referenced by `cid:`.
    Inline,
}

impl Disposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Disposition::Attachment => "attachment",
            Disposition::Inline => "inline",
        }
    }
}

/// A non-body part: attachment, inline image, forwarded message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartInfo {
    /// Part id for [`part_bytes`].
    pub idx: u32,
    pub mime: String,
    pub filename: Option<String>,
    /// Decoded size in bytes.
    pub size: u64,
    pub content_id: Option<String>,
    pub disposition: Disposition,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedMessage {
    /// Plain text of the body; converted from HTML when there is no text
    /// part.
    pub text: Option<String>,
    pub html: Option<String>,
    pub parts: Vec<PartInfo>,
    pub warnings: Vec<String>,
}

impl ParsedMessage {
    /// Nothing could be read from the message.
    pub fn is_unreadable(&self) -> bool {
        self.text.is_none() && self.html.is_none() && self.parts.is_empty()
    }
}

pub fn parse(raw: &[u8]) -> ParsedMessage {
    catch_unwind(AssertUnwindSafe(|| parse_inner(raw))).unwrap_or_else(|_| ParsedMessage {
        warnings: vec!["parser panicked".into()],
        ..Default::default()
    })
}

fn parse_inner(raw: &[u8]) -> ParsedMessage {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return ParsedMessage {
            warnings: vec!["not a parsable message".into()],
            ..Default::default()
        };
    };
    let mut out = ParsedMessage::default();
    let html: Vec<String> = msg.html_bodies().map(|s| s.into_owned()).collect();
    let text: Vec<String> = msg.text_bodies().map(|s| s.into_owned()).collect();
    if !html.is_empty() && msg.html_body().any(|p| matches!(p.kind(), PartKind::Html)) {
        out.html = Some(html.join("\n"));
    }
    if !text.is_empty() {
        out.text = Some(text.join("\n"));
    }

    // Another rendering of the body (a Gmail emoji reaction, AMP HTML) sits
    // next to the text and HTML in a multipart/alternative: not a part to
    // list unless it is plainly a file.
    let alternatives: Vec<u32> = msg
        .root()
        .parts()
        .filter(|p| {
            p.content_type()
                .and_then(|ct| ct.subtype())
                .is_some_and(|sub| sub.eq_ignore_ascii_case("alternative"))
        })
        .flat_map(|p| p.children().map(|c| c.id()).collect::<Vec<_>>())
        .collect();

    // Parts of the top-level message only: a forwarded message is listed
    // as one `message/rfc822` part, not as its own pieces.
    for part in msg.root().parts() {
        if alternatives.contains(&part.id())
            && part.attachment_name().is_none()
            && !part
                .content_disposition()
                .is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"))
        {
            continue;
        }
        if part.has_problems() {
            out.warnings
                .push(format!("part {}: decoding problems", part.id()));
        }
        if let Some(info) = part_info(&part) {
            out.parts.push(info);
        }
    }
    out
}

fn part_info(part: &MessagePart<'_>) -> Option<PartInfo> {
    let in_body = part.in_text_body() || part.in_html_body();
    match part.kind() {
        PartKind::Multipart => return None,
        PartKind::Text | PartKind::Html if in_body && !part.is_attachment() => return None,
        _ => {}
    }
    let mime = part
        .content_type()
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub),
            None => ct.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".into())
        .to_ascii_lowercase();
    // mail-parser files inline images under attachments too, so decide
    // from the header: explicit `inline`, or no disposition but a
    // Content-ID (referenced from the HTML by `cid:`).
    let declared = part
        .content_disposition()
        .map(|d| d.ctype().to_ascii_lowercase());
    let inline = match declared.as_deref() {
        Some("inline") => true,
        Some(_) => false,
        None => part.content_id().is_some(),
    };
    let disposition = if inline && !matches!(part.kind(), PartKind::Message(_)) {
        Disposition::Inline
    } else {
        Disposition::Attachment
    };
    Some(PartInfo {
        idx: part.id(),
        mime,
        filename: part.attachment_name().map(str::to_owned),
        size: part.decoded_len() as u64,
        content_id: part.content_id().map(str::to_owned),
        disposition,
    })
}

/// The decoded bytes of part `idx` (as listed in [`ParsedMessage::parts`]).
pub fn part_bytes(raw: &[u8], idx: u32) -> Option<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| {
        let msg = MessageParser::default().parse(raw)?;
        Some(msg.part(idx)?.decoded().into_owned())
    }))
    .ok()
    .flatten()
}
