//! The outgoing message: a draft turned into raw RFC 5322 bytes.

use super::prefill::{addr_key, clean_with_cids};
use super::{AttachmentRef, Draft, html_to_text};
use crate::blobs::BlobStore;
use crate::{CoreError, Result};
use mail_builder::MessageBuilder;
use mail_builder::headers::address::Address;
use mail_builder::headers::content_type::ContentType;
use mail_builder::mime::MimePart;

/// Gmail refuses messages larger than this.
pub const MAX_SEND_BYTES: usize = 25 * 1024 * 1024;

/// Why a draft cannot be sent as it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ComposeError {
    #[error("add at least one recipient")]
    NoRecipients,
    #[error("not a valid address: {0}")]
    BadAddress(String),
    #[error("the message is {bytes} bytes, over Gmail's 25 MB limit")]
    TooLarge { bytes: usize },
    #[error("attachment is missing: {0}")]
    MissingAttachment(String),
    #[error("this mail is already being sent")]
    AlreadyQueued,
    #[error("this draft was changed in Gmail; check the new version first")]
    Changed,
    #[error("this draft was sent or deleted in Gmail; it may have gone out already")]
    Removed,
}

/// A message ready for SMTP.
#[derive(Debug, Clone)]
pub struct Built {
    pub raw: Vec<u8>,
    /// With angle brackets: `<hex@domain>`.
    pub message_id: String,
    /// Every recipient address (To, Cc, Bcc), once each.
    pub envelope: Vec<String>,
}

/// Largest message Gmail takes by IMAP: its `APPENDLIMIT` capability
/// (spike S1).
pub const MAX_APPEND_BYTES: usize = 35_651_584;

/// Builds the raw message for `draft`, sent by `from` (`a@x.com` or
/// `Name <a@x.com>`) at `now` (unix seconds). Bcc goes only into [`Built::envelope`].
pub fn build(draft: &Draft, from: &str, blobs: &BlobStore, now: i64) -> Result<Built> {
    let to = parse_list(&draft.to)?;
    let cc = parse_list(&draft.cc)?;
    let bcc = parse_list(&draft.bcc)?;
    let mut envelope: Vec<String> = Vec::new();
    for (_, email) in to.iter().chain(&cc).chain(&bcc) {
        let key = email.to_lowercase();
        if !envelope.contains(&key) {
            envelope.push(key);
        }
    }
    if envelope.is_empty() {
        return Err(ComposeError::NoRecipients.into());
    }

    let (msg, message_id) = message(draft, from, [&to, &cc], blobs, now)?;
    let raw = msg.write_to_vec()?;
    if raw.len() > MAX_SEND_BYTES {
        return Err(ComposeError::TooLarge { bytes: raw.len() }.into());
    }
    Ok(Built {
        raw,
        message_id,
        envelope,
    })
}

/// Builds the copy of `draft` for Gmail's Drafts folder. Unlike [`build`] it
/// needs no recipient, carries Bcc as a header and leaves out entries that
/// are no address. The Message-ID is new every time: a sent mail is looked
/// up by it, and a draft must never be taken for that mail.
pub fn build_draft(draft: &Draft, from: &str, blobs: &BlobStore, now: i64) -> Result<Built> {
    let valid = |list: &[String]| -> Vec<(String, String)> {
        list.iter().filter_map(|s| parse_address(s)).collect()
    };
    let (to, cc, bcc) = (valid(&draft.to), valid(&draft.cc), valid(&draft.bcc));
    let (mut msg, message_id) = message(draft, from, [&to, &cc], blobs, now)?;
    if !bcc.is_empty() {
        msg = msg.bcc(addresses(&bcc));
    }
    Ok(Built {
        raw: msg.write_to_vec()?,
        message_id,
        envelope: Vec::new(),
    })
}

/// The message with everything but Bcc, and its Message-ID in angle
/// brackets.
fn message<'a>(
    draft: &'a Draft,
    from: &str,
    [to, cc]: [&[(String, String)]; 2],
    blobs: &BlobStore,
    now: i64,
) -> Result<(MessageBuilder<'a>, String)> {
    let from = draft.from.as_deref().unwrap_or(from);
    let from = parse_address(from).ok_or_else(|| ComposeError::BadAddress(from.to_owned()))?;
    // The ID is searched for over IMAP, which takes plain ASCII only.
    let domain = from
        .1
        .rsplit_once('@')
        .map(|(_, d)| d)
        .filter(|d| {
            d.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        })
        .unwrap_or("localhost");
    let id = format!("{}@{domain}", random_hex());
    let text = if draft.text.trim().is_empty() {
        html_to_text(&draft.html, 78).map_err(|e| CoreError::Parse(format!("html to text: {e}")))?
    } else {
        draft.text.clone()
    };

    let mut msg = MessageBuilder::new()
        .from(address(&from))
        .subject(draft.subject.as_str())
        .date(now)
        .message_id(id.clone());
    if !to.is_empty() {
        msg = msg.to(addresses(to));
    }
    if !cc.is_empty() {
        msg = msg.cc(addresses(cc));
    }
    if let Some(irt) = &draft.in_reply_to {
        msg = msg.in_reply_to(strip(irt));
    }
    if let Some(refs) = &draft.references {
        let ids: Vec<String> = refs.split_whitespace().map(strip).collect();
        if !ids.is_empty() {
            msg = msg.references(ids);
        }
    }
    Ok((msg.body(body(draft, text, blobs)?), format!("<{id}>")))
}

/// `mixed(related(alternative(text, html), cid images), files)`, without
/// the levels that would hold a single part. An inline image the HTML no
/// longer shows was removed by the user and is left out.
fn body<'a>(draft: &'a Draft, text: String, blobs: &BlobStore) -> Result<MimePart<'a>> {
    let part = |a: &'a AttachmentRef| -> Result<MimePart<'a>> {
        let bytes = blobs
            .get(&a.blob)
            .map_err(|_| ComposeError::MissingAttachment(a.name.clone()))?;
        let part = MimePart::new(a.mime.as_str(), bytes);
        Ok(match &a.content_id {
            // The builder writes the ID as it is; it must not end the header.
            Some(cid) => part.cid(cid.replace(char::is_control, "")).header(
                "Content-Disposition",
                ContentType::new("inline").attribute("filename", a.name.as_str()),
            ),
            None => part.attachment(a.name.as_str()),
        })
    };
    let shown = clean_with_cids(&draft.html).1;
    let mut body = MimePart::new(
        "multipart/alternative",
        vec![
            MimePart::new("text/plain", text),
            MimePart::new("text/html", draft.html.as_str()),
        ],
    );
    for (kind, inline) in [("multipart/related", true), ("multipart/mixed", false)] {
        let parts = draft
            .attachments
            .iter()
            .filter(|a| match &a.content_id {
                Some(cid) => inline && shown.contains(cid),
                None => !inline,
            })
            .map(part)
            .collect::<Result<Vec<_>>>()?;
        if !parts.is_empty() {
            body = MimePart::new(kind, std::iter::once(body).chain(parts).collect::<Vec<_>>());
        }
    }
    Ok(body)
}

/// `(display name, address)` for each entry; fails on the first bad one.
fn parse_list(list: &[String]) -> Result<Vec<(String, String)>> {
    list.iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_address(s).ok_or_else(|| ComposeError::BadAddress(s.clone()).into()))
        .collect()
}

/// `Name <a@x.com>`, `"Name" <a@x.com>` or `a@x.com`.
pub fn parse_address(s: &str) -> Option<(String, String)> {
    let s = s.trim();
    let email = addr_key(s);
    let name = match s.rfind('<') {
        Some(i) => s[..i].trim().trim_matches('"').trim().to_owned(),
        None => String::new(),
    };
    valid_email(&email).then(|| {
        // Keep the user's spelling of the address, not the lowercased key.
        let original = match (s.rfind('<'), s.rfind('>')) {
            (Some(a), Some(b)) if a < b => s[a + 1..b].trim(),
            _ => s,
        };
        (name, original.to_owned())
    })
}

fn valid_email(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !e
            .chars()
            .any(|c| c.is_whitespace() || c == '<' || c == '>' || c == ',')
}

fn addresses(list: &[(String, String)]) -> Address<'static> {
    Address::from(list.iter().map(address).collect::<Vec<_>>())
}

fn address((name, email): &(String, String)) -> Address<'static> {
    if name.is_empty() {
        Address::from(email.clone())
    } else {
        Address::from((name.clone(), email.clone()))
    }
}

fn strip(id: &str) -> String {
    id.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_owned()
}

pub(crate) fn random_hex() -> String {
    let mut buf = [0u8; 16];
    getrandom::fill(&mut buf).expect("the OS random source is available");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}
