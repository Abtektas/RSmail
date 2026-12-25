//! Writing mail: drafts, reply and forward prefill, and the outgoing MIME.

pub mod import;
pub mod mime;
pub mod prefill;

use crate::blobs::BlobHash;
use serde::{Deserialize, Serialize};

/// What a draft was started as. Decides the prefill and the headers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    #[default]
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl DraftKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DraftKind::New => "new",
            DraftKind::Reply => "reply",
            DraftKind::ReplyAll => "reply_all",
            DraftKind::Forward => "forward",
        }
    }

    pub fn parse(s: &str) -> Option<DraftKind> {
        Some(match s {
            "new" => DraftKind::New,
            "reply" => DraftKind::Reply,
            "reply_all" => DraftKind::ReplyAll,
            "forward" => DraftKind::Forward,
            _ => return None,
        })
    }
}

/// Row id of a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DraftId(pub i64);

/// A file attached to a draft. The bytes live in the blob store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    pub blob: BlobHash,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Set for an image the HTML shows by `cid:` (without angle brackets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_id: Option<String>,
}

/// HTML as plain text for a reader: links become footnotes, bold or italic
/// text carries no `*` markers, and each table cell is a paragraph of its own.
/// Lines are wrapped at `width`, but only at spaces, so that an address stays
/// whole.
pub(crate) fn mail_text(html: &str, width: usize) -> Result<String, html2text::Error> {
    // Wide enough that the converter, which cuts long words, does not wrap.
    let text = html2text::config::plain_no_decorate()
        .link_footnotes(true)
        .raw_mode(true)
        .string_from_read(html.as_bytes(), 100_000)?;
    let mut out = String::new();
    let mut empty = 0;
    for line in text.lines().map(str::trim_end) {
        empty = if line.is_empty() { empty + 1 } else { 0 };
        if empty <= 2 {
            wrap(line, width, &mut out);
        }
    }
    Ok(out)
}

/// Adds `line` to `out`, wrapped at spaces. The next lines repeat its quote
/// marks and indent, and line up with the text of a list item.
fn wrap(line: &str, width: usize, out: &mut String) {
    let text = line.trim_start_matches(['>', ' ']);
    let prefix = &line[..line.len() - text.len()];
    let marker = text.split(' ').next().unwrap_or("");
    let number = marker.strip_suffix('.').unwrap_or("");
    let listed = marker == "*" || !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    let hang = if listed { marker.len() + 1 } else { 0 };
    out.push_str(prefix);
    let mut at = prefix.len();
    for (i, word) in text.split(' ').enumerate() {
        let len = word.chars().count();
        if i > 0 && at + 1 + len > width && at > prefix.len() + hang {
            out.push('\n');
            out.push_str(prefix);
            out.push_str(&" ".repeat(hang));
            at = prefix.len() + hang;
        } else if i > 0 {
            out.push(' ');
            at += 1;
        }
        out.push_str(word);
        at += len;
    }
    out.push('\n');
}

/// HTML as text for [`import::digest`] only. Digests are stored: another
/// text here makes every synced draft look changed.
pub(crate) fn html_to_text(html: &str, width: usize) -> Result<String, html2text::Error> {
    html2text::config::plain_no_decorate()
        .link_footnotes(true)
        .string_from_read(html.as_bytes(), width)
}

/// A mail being written. Recipients are RFC 5322 address strings
/// (`a@x.com` or `Name <a@x.com>`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub id: Option<DraftId>,
    pub kind: DraftKind,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub html: String,
    pub text: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    /// `gm_msgid` of the forwarded message.
    pub forward_of: Option<u64>,
    pub attachments: Vec<AttachmentRef>,
    pub updated_at: i64,
    /// Sender, if it is not the account address: a draft can come from Gmail
    /// with another "Send mail as" address.
    pub from: Option<String>,
    /// The content revision this copy was read at (0: not saved yet). A save
    /// based on an older revision becomes a draft of its own.
    pub rev: i64,
    /// Gmail's copy was sent or deleted there: this text may have gone out
    /// already. A save never clears it; see [`crate::store::Store::allow_send`].
    pub removed: bool,
    /// S/MIME: sign it with the card of the user.
    pub sign: bool,
    /// S/MIME: encrypt it. Such a draft never goes to the server.
    pub encrypt: bool,
}

/// Where a draft is after a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedDraft {
    pub id: DraftId,
    pub rev: i64,
}

/// What Gmail has of a draft.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftSync {
    /// Gmail has a copy (maybe an older one).
    pub in_gmail: bool,
    /// Gmail has the latest content.
    pub synced: bool,
    /// Why the last upload was refused.
    pub error: Option<String>,
}

impl Draft {
    /// The start of the body as one line of plain text, at most `max`
    /// characters, for draft lists.
    pub fn preview(&self, max: usize) -> String {
        let text = if self.text.trim().is_empty() {
            // Not `html_to_text`: it lays out tables, which can take seconds.
            mail_parser::decoders::html::html_to_text(&self.html)
        } else {
            self.text.clone()
        };
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        line.chars().take(max).collect()
    }
}
