//! The outgoing message: a draft turned into raw RFC 5322 bytes.

use super::Draft;
use super::prefill::addr_key;
use crate::blobs::BlobStore;
use crate::{CoreError, Result};
use mail_builder::MessageBuilder;
use mail_builder::headers::address::Address;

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

/// Builds the raw message for `draft`, sent by `from` at `now` (unix
/// seconds). Bcc goes only into [`Built::envelope`].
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

    let domain = from.rsplit_once('@').map_or("localhost", |(_, d)| d);
    let id = format!("{}@{domain}", random_hex());
    let text = if draft.text.trim().is_empty() {
        html2text::from_read(draft.html.as_bytes(), 78)
            .map_err(|e| CoreError::Parse(format!("html to text: {e}")))?
    } else {
        draft.text.clone()
    };

    let mut msg = MessageBuilder::new()
        .from(from)
        .subject(draft.subject.as_str())
        .date(now)
        .message_id(id.clone())
        .html_body(draft.html.as_str())
        .text_body(text);
    if !to.is_empty() {
        msg = msg.to(addresses(&to));
    }
    if !cc.is_empty() {
        msg = msg.cc(addresses(&cc));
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
    for a in &draft.attachments {
        let bytes = blobs
            .get(&a.blob)
            .map_err(|_| ComposeError::MissingAttachment(a.name.clone()))?;
        msg = msg.attachment(a.mime.clone(), a.name.clone(), bytes);
    }
    let raw = msg.write_to_vec()?;
    if raw.len() > MAX_SEND_BYTES {
        return Err(ComposeError::TooLarge { bytes: raw.len() }.into());
    }
    Ok(Built {
        raw,
        message_id: format!("<{id}>"),
        envelope,
    })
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
    let items: Vec<Address<'static>> = list
        .iter()
        .map(|(n, e)| {
            if n.is_empty() {
                Address::from(e.clone())
            } else {
                Address::from((n.clone(), e.clone()))
            }
        })
        .collect();
    Address::from(items)
}

fn strip(id: &str) -> String {
    id.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_owned()
}

fn random_hex() -> String {
    let mut buf = [0u8; 16];
    getrandom::fill(&mut buf).expect("the OS random source is available");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}
