//! MIME parsing of raw RFC 822 messages, via `mail-parser`.
//!
//! Parsing never panics and never fails outright: what cannot be read is
//! reported in `warnings`, and the raw message is always kept.

use mail_parser::decoders::html::html_to_text;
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

/// Names that make a `<...>` markup in [`readable_text`].
const HTML_TAGS: &[&str] = &[
    "!doctype",
    "?xml",
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "big",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "font",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "meta",
    "nav",
    "nobr",
    "noscript",
    "o:p",
    "ol",
    "option",
    "p",
    "path",
    "picture",
    "pre",
    "q",
    "s",
    "samp",
    "script",
    "section",
    "select",
    "small",
    "source",
    "span",
    "strike",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "video",
    "wbr",
];

/// Body text as a person should read it: HTML that a sender put in it is
/// removed and entities are decoded. Angle brackets that do not form an HTML
/// tag (addresses, URLs, `a < b`) stay.
pub(crate) fn readable_text(text: &str) -> String {
    // Twice: markup that arrived escaped is tags only after its entities
    // were decoded.
    strip_markup(&strip_markup(text))
}

fn strip_markup(text: &str) -> String {
    let mut pieces = text.split('<');
    let mut escaped = String::with_capacity(text.len());
    escaped.push_str(pieces.next().unwrap_or_default());
    for rest in pieces {
        escaped.push_str(if starts_markup(rest) { "<" } else { "&lt;" });
        escaped.push_str(rest);
    }
    html_to_text(&escaped)
}

/// Whether `rest`, the text between one `<` and the next, continues the
/// first one as a tag or a comment.
fn starts_markup(rest: &str) -> bool {
    if rest.starts_with("!--") || rest.starts_with("![") {
        return true;
    }
    let tag = rest.strip_prefix('/').unwrap_or(rest);
    let name = tag
        .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or_default();
    rest.contains('>') && HTML_TAGS.iter().any(|t| t.eq_ignore_ascii_case(name))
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

/// Whether Gmail authenticated the domain of `from` (a `From:` value) for
/// this message; the `From:` header alone is only the sender's claim.
///
/// Only the topmost `Authentication-Results` is read, the one Gmail adds on
/// receipt above every header the sender wrote, and only if it names
/// `mx.google.com`. It must show a DMARC pass for that domain, or a DKIM
/// pass signed by that domain or a parent of it.
pub fn sender_authenticated(raw: &[u8], from: &str) -> bool {
    catch_unwind(AssertUnwindSafe(|| sender_authenticated_inner(raw, from))).unwrap_or(false)
}

fn sender_authenticated_inner(raw: &[u8], from: &str) -> bool {
    let addr = match (from.rfind('<'), from.rfind('>')) {
        (Some(a), Some(b)) if a < b => &from[a + 1..b],
        _ => from,
    };
    let domain = match addr.trim().rsplit_once('@') {
        Some((_, d)) if !d.is_empty() => d.to_ascii_lowercase(),
        _ => return false,
    };
    let Some(msg) = MessageParser::default().parse_headers(raw) else {
        return false;
    };
    let Some(header) = msg.headers().all("Authentication-Results").next() else {
        return false;
    };
    let Some(value) = std::str::from_utf8(header.raw_value())
        .ok()
        .and_then(strip_comments)
    else {
        return false;
    };
    let mut results = value.split(';');
    let authserv = results.next().unwrap_or_default().split_whitespace().next();
    if !authserv.is_some_and(|id| id.eq_ignore_ascii_case("mx.google.com")) {
        return false;
    }
    results.any(|res| {
        let mut words = res.split_whitespace();
        let Some((method, result)) = words.next().and_then(|w| w.split_once('=')) else {
            return false;
        };
        let props: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
        let prop = |name: &str| {
            props
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.to_ascii_lowercase())
        };
        if !result.eq_ignore_ascii_case("pass") {
            return false;
        }
        if method.eq_ignore_ascii_case("dmarc") {
            prop("header.from").is_some_and(|d| d == domain)
        } else if method.eq_ignore_ascii_case("dkim") {
            prop("header.d")
                .or_else(|| prop("header.i"))
                .map(|v| v.rsplit_once('@').map_or(v.clone(), |(_, d)| d.to_owned()))
                .is_some_and(|d| {
                    !d.is_empty() && (d == domain || domain.ends_with(&format!(".{d}")))
                })
        } else {
            false
        }
    })
}

/// An `Authentication-Results` value without its comments and quoted
/// strings. `None` when it cannot be read safely: a backslash, a quote
/// inside a comment, or unbalanced parentheses or quotes. Gmail echoes
/// sender-chosen addresses in its comments, so a quote there could close a
/// comment early and slip in a result of the sender's own.
fn strip_comments(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut depth = 0u32;
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '\\' => return None,
            '"' if depth > 0 => return None,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => {
                depth += 1;
                out.push(' ');
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                out.push(' ');
            }
            _ if depth > 0 => {}
            _ => out.push(c),
        }
    }
    (depth == 0 && !quoted).then_some(out)
}
