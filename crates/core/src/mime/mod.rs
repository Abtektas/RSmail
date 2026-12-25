//! MIME parsing of raw RFC 822 messages, via `mail-parser`.
//!
//! Parsing never panics and never fails outright: what cannot be read is
//! reported in `warnings`, and the raw message is always kept.

mod limits;

use mail_parser::decoders::html::html_to_text;
use mail_parser::{MessageParser, MessagePart, PartKind};
use std::collections::HashSet;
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
    // A signed mail can hold its text inside the signature.
    let inner = crate::smime::unwrapped(raw);
    let raw = inner.as_deref().unwrap_or(raw);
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
        let html = html.join("\n");
        if limits::is_workable(&html) {
            out.html = Some(html);
        } else {
            // The text of the mail is shown instead.
            out.warnings.push("html too deep or too large".into());
        }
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
        filename: part.attachment_name().map(plain_name),
        size: part.decoded_len() as u64,
        content_id: part.content_id().map(str::to_owned),
        disposition,
    })
}

/// Characters that show nothing or change how the text around them looks. The
/// two joiners are not among them: emoji and some scripts need them.
pub fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{200b}' | '\u{200e}'
            | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}'
            | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e007f}')
}

/// A file name that cannot hide its real ending behind [`is_deceptive`]
/// characters or a long gap.
fn plain_name(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ").replace(is_deceptive, "_")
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

/// Elements whose content is not shown.
const HIDDEN: [&str; 4] = ["head", "style", "script", "template"];

fn strip_markup(text: &str) -> String {
    let mut split = text.split('<');
    let mut escaped = String::with_capacity(text.len());
    escaped.push_str(split.next().unwrap_or_default());
    let pieces: Vec<&str> = split.collect();
    let last_tag = |name: &str| {
        pieces
            .iter()
            .rposition(|p| split_tag(p).is_some_and(|(n, _)| n.eq_ignore_ascii_case(name)))
    };
    // Content is hidden only in an HTML document, not in a mail that quotes
    // some code, and only up to an end tag or `-->` that is really there:
    // without one the rest of the text would go too.
    let document = ["!doctype", "html", "body"]
        .iter()
        .any(|name| last_tag(name).is_some());
    let hidden_until = HIDDEN.map(|name| document.then(|| last_tag(&format!("/{name}"))).flatten());
    let comment_until = pieces.iter().rposition(|p| p.contains("-->"));
    for (i, rest) in pieces.iter().enumerate() {
        if (rest.starts_with("!--") && comment_until >= Some(i))
            || (rest.starts_with("![") && rest.contains('>'))
        {
            escaped.push('<');
            escaped.push_str(rest);
        } else if let Some((name, after)) = split_tag(rest) {
            let bare = name.trim_start_matches('/');
            let hidden = HIDDEN.iter().position(|h| h.eq_ignore_ascii_case(bare));
            if hidden.is_none_or(|h| hidden_until[h] >= Some(i)) {
                // Without its attributes: a quote that is never closed in
                // one would hide all the text behind it.
                escaped.extend(["<", name, ">", after]);
            } else {
                escaped.extend([" ", after]);
            }
        } else {
            escaped.push_str("&lt;");
            escaped.push_str(rest);
        }
    }
    html_to_text(&escaped)
}

/// Splits `rest`, the text between one `<` and the next, into a tag's name
/// (with the `/` of an end tag) and the text behind the tag. `None` if it is
/// not an HTML tag.
fn split_tag(rest: &str) -> Option<(&str, &str)> {
    let slash = usize::from(rest.starts_with('/'));
    let len = rest[slash..].find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')?;
    let (name, attrs) = rest.split_at(slash + len);
    if !HTML_TAGS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(&name[slash..]))
    {
        return None;
    }
    let end = tag_end(attrs).or_else(|| attrs.find('>'))?;
    Some((name, &attrs[end + 1..]))
}

/// Where the `>` that ends a tag is, passing over those in quoted attribute
/// values.
fn tag_end(attrs: &str) -> Option<usize> {
    let mut pos = 0;
    loop {
        let at = pos + attrs[pos..].find(['=', '>'])?;
        if attrs[at..].starts_with('>') {
            return Some(at);
        }
        pos = at + 1;
        let value = attrs[pos..].trim_start();
        if let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\''))
            && let Some(len) = value[1..].find(quote)
        {
            pos = attrs.len() - value.len() + len + 2;
        }
    }
}

/// The words of `s` in lower case, without punctuation.
pub(crate) fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

/// The words of the text part that the HTML of the same mail does not have,
/// each once, in order. The window shows the HTML, so a reader of the text
/// part can get something the user never saw. An address of a website counts
/// by its host. For text that the HTML has but hides, see
/// [`crate::render::words_hidden_in_html`].
pub fn words_not_in_html(m: &ParsedMessage) -> Vec<String> {
    let (Some(text), Some(html)) = (&m.text, &m.html) else {
        return Vec::new();
    };
    let mut known: HashSet<String> = words(&html_to_text(html)).collect();
    let source = html.to_lowercase();
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let found = match token.split_once("://") {
            Some((_, rest)) => {
                let end = rest.find(['/', '?', '#', '>', ')', ']']);
                let host = rest[..end.unwrap_or(rest.len())].to_lowercase();
                if source.contains(&host) {
                    continue;
                }
                vec![host]
            }
            None => words(token).collect(),
        };
        out.extend(found.into_iter().filter(|w| known.insert(w.clone())));
    }
    out
}

/// The decoded bytes of part `idx` (as listed in [`ParsedMessage::parts`]).
pub fn part_bytes(raw: &[u8], idx: u32) -> Option<Vec<u8>> {
    parts_bytes(raw, &[idx])?.pop()
}

/// [`part_bytes`] of several parts, for the cost of one. `None` if one of
/// them is missing.
pub fn parts_bytes(raw: &[u8], idxs: &[u32]) -> Option<Vec<Vec<u8>>> {
    catch_unwind(AssertUnwindSafe(|| {
        let inner = crate::smime::unwrapped(raw);
        let msg = MessageParser::default().parse(inner.as_deref().unwrap_or(raw))?;
        idxs.iter()
            .map(|idx| Some(msg.part(*idx)?.decoded().into_owned()))
            .collect()
    }))
    .ok()
    .flatten()
}

/// How many first bytes [`image_type`] looks at, at most.
pub const IMAGE_TYPE_BYTES: usize = 12;

/// `png`, `jpeg`, `gif` or `webp`, by the first bytes.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        _ if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") => Some("webp"),
        _ => None,
    }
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
