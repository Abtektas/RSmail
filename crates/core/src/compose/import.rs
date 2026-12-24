//! A draft read back from its raw message, as Gmail stores it.

use super::prefill::{QUOTE_MARK, addr_key, clean_with, escape, mailbox_key};
use super::{AttachmentRef, Draft, DraftKind, html_to_text};
use crate::blobs::BlobStore;
use crate::gmail::format_mailbox;
use crate::mime::{self, PartInfo};
use crate::render::{GENERIC_ATTRS, is_quote_start};
use crate::{CoreError, Result};
use mail_parser::MessageParser;
use sha2::{Digest, Sha256};
use std::borrow::Cow;

/// Reads a draft from `raw`; its files go to the blob store. `None` if the
/// message cannot be read. `me` is the account address: a draft with another
/// sender keeps it. `updated_at` is left at 0.
pub fn import(raw: &[u8], blobs: &BlobStore, me: &str) -> Result<Option<Draft>> {
    let parsed = mime::parse(raw);
    let headers = std::panic::catch_unwind(|| headers(raw)).ok().flatten();
    let Some(mut draft) = headers.filter(|_| parsed.warnings.is_empty()) else {
        return Ok(None);
    };
    draft.from = draft.from.filter(|f| mailbox_key(f) != mailbox_key(me));
    let mut cids = Vec::new();
    draft.html = match (&parsed.html, &parsed.text) {
        (Some(html), _) => {
            let (html, found) = clean_draft(html);
            cids = found;
            html
        }
        (None, Some(text)) => paragraphs(text),
        (None, None) => String::new(),
    };
    draft.attachments = attachments(raw, parsed.parts, &cids, blobs)?;
    Ok(Some(draft))
}

/// Identifies what a draft says, whoever wrote the message: sender,
/// recipients, subject, text and files. Gmail saves an unchanged draft again as a new
/// message with rewritten HTML; both have the same digest. Formatting does
/// not count.
pub fn digest(d: &Draft) -> String {
    let mut h = Sha256::new();
    let mut field = |s: &str| {
        h.update((s.len() as u64).to_be_bytes());
        h.update(s);
    };
    field(&d.from.as_deref().map(addr_key).unwrap_or_default());
    for list in [&d.to, &d.cc, &d.bcc] {
        let mut addrs: Vec<String> = list.iter().map(|a| addr_key(a)).collect();
        addrs.sort_unstable();
        addrs.dedup();
        field(&addrs.join(","));
    }
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    field(&words(&d.subject));
    // Text the converter cannot read counts as it is.
    field(&words(
        &html_to_text(&d.html, 10_000).unwrap_or_else(|_| d.html.clone()),
    ));
    let mut files: Vec<String> = d
        .attachments
        .iter()
        .map(|a| format!("{}:{}", a.blob.0, a.content_id.as_deref().unwrap_or("")))
        .collect();
    files.sort_unstable();
    for f in &files {
        field(f);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The non-body parts of `raw` as attachments. `cids` are the Content-IDs
/// the HTML shows.
pub fn attachments(
    raw: &[u8],
    parts: Vec<PartInfo>,
    cids: &[String],
    blobs: &BlobStore,
) -> Result<Vec<AttachmentRef>> {
    let idxs: Vec<u32> = parts.iter().map(|p| p.idx).collect();
    let all = mime::parts_bytes(raw, &idxs).ok_or(CoreError::NotFound)?;
    parts
        .into_iter()
        .zip(all)
        .map(|(part, bytes)| {
            // What the HTML shows decides, not the declared disposition:
            // some senders, and Gmail web in drafts, mark `cid:` images as
            // attachments. An inline part nothing shows goes along as a
            // file, so it is not lost. So does one that is no image: the
            // window lists files only, and the user must see what goes out.
            let image = part.mime.starts_with("image/") || mime::image_type(&bytes).is_some();
            let content_id = part
                .content_id
                .map(|c| c.trim().trim_matches(['<', '>']).to_owned())
                .filter(|c| image && cids.contains(c));
            Ok(AttachmentRef {
                blob: blobs.put(&bytes)?,
                name: part
                    .filename
                    .unwrap_or_else(|| format!("attachment-{}", part.idx)),
                mime: part.mime,
                size: bytes.len() as u64,
                content_id,
            })
        })
        .collect()
}

fn headers(raw: &[u8]) -> Option<Draft> {
    let h = MessageParser::default().parse_headers(raw)?;
    let list = |a: Option<mail_parser::AddressList<'_>>| -> Vec<String> {
        a.map(|l| l.mailboxes().map(format_mailbox).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect()
    };
    let bracketed = |s: &str| format!("<{s}>");
    let in_reply_to = h.in_reply_to().and_then(|l| l.get(0).map(bracketed));
    Some(Draft {
        kind: match in_reply_to {
            Some(_) => DraftKind::Reply,
            None => DraftKind::New,
        },
        from: list(h.from()).into_iter().next(),
        to: list(h.to()),
        cc: list(h.cc()),
        bcc: list(h.bcc()),
        subject: h.subject().unwrap_or_default().to_owned(),
        in_reply_to,
        references: h
            .references()
            .map(|l| {
                (0..l.len())
                    .filter_map(|i| l.get(i))
                    .map(bracketed)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|r| !r.is_empty()),
        ..Default::default()
    })
}

/// Sanitised draft HTML with [`QUOTE_MARK`] before the quoted part, and the
/// Content-IDs it shows. Styles stay: only an edit in the editor may
/// simplify them.
fn clean_draft(html: &str) -> (String, Vec<String>) {
    let clean = |html: &str, comments: bool| {
        let mut b = ammonia::Builder::default();
        b.add_tags(["font", "center"])
            .add_generic_attributes(GENERIC_ATTRS)
            .add_tag_attributes("font", ["color", "face", "size"])
            .add_tag_attributes("blockquote", ["type"])
            .strip_comments(!comments);
        clean_with(b, html, |_, val| Some(Cow::Borrowed(val)))
    };
    // Well-formed first, so that a tag is found as a tag.
    let (whole, cids) = clean(html, true);
    let html = match quote_at(&whole) {
        Some(i) => format!(
            "{}{QUOTE_MARK}{}",
            clean(&whole[..i], false).0,
            clean(&whole[i..], false).0
        ),
        None => clean(&whole, false).0,
    };
    (html, cids)
}

fn quote_at(html: &str) -> Option<usize> {
    let mark = html.find(QUOTE_MARK);
    let from = mark.unwrap_or(0);
    let quote = html[from..]
        .match_indices('<')
        .map(|(i, _)| from + i)
        .find(|&i| is_quote_start(tag_at(html, i)));
    match quote {
        Some(i) if answered_below(&html[i..]) => None,
        _ => mark.or(quote),
    }
}

fn tag_at(html: &str, i: usize) -> &str {
    &html[i..html[i..].find('>').map_or(html.len(), |e| i + e + 1)]
}

/// Whether the user wrote below the quote that starts `html`, or between
/// its parts. The quote is kept out of the editor, and this text must not be.
fn answered_below(html: &str) -> bool {
    let after = |start: usize| visible(&html[start + element_len(&html[start..])..]);
    // A forwarded mail can have quotes and text below them itself.
    let forwarded = plain(html).trim_start().starts_with("-----");
    after(0) || (!forwarded && html.find("<blockquote").is_some_and(after))
}

/// Length of the element at the start of `html`, with its end tag.
fn element_len(html: &str) -> usize {
    let name: String = html[1..]
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut depth = 0;
    for (i, _) in html.match_indices('<') {
        let rest = &html[i..];
        if rest.starts_with(&close) {
            depth -= 1;
            if depth == 0 {
                return i + close.len();
            }
        } else if rest.starts_with(&open) && rest[open.len()..].starts_with([' ', '>']) {
            depth += 1;
        }
    }
    html.len()
}

/// The text of `html` with its tags left out.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
}

fn visible(html: &str) -> bool {
    html.contains("<img") || !plain(html).trim().is_empty()
}

/// Plain text as the editor writes it: one paragraph per line.
fn paragraphs(text: &str) -> String {
    text.trim_end()
        .lines()
        .map(|l| format!("<p>{}</p>", escape(l)))
        .collect()
}
