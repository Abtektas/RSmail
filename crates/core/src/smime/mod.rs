//! S/MIME: encrypted and signed mail (RFC 8551). The private key stays on a
//! smart card, which a PKCS#11 library reads; see [`card`].
//!
//! What was encrypted stays in memory: it never goes to the database, the
//! search index or the disk.

pub mod card;
pub mod cert;
pub mod cms;
mod der;
pub mod write;

use crate::mime::{self, ParsedMessage};
use cert::{Cert, Roots};
use cms::{Content, Enveloped, Recipient};
use mail_parser::MessageParser;
use std::panic::{AssertUnwindSafe, catch_unwind};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, SmimeError>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SmimeError {
    #[error("no PKCS#11 library")]
    NoModule,
    #[error("the PKCS#11 library cannot be used")]
    BadModule,
    #[error("no smart card")]
    NoCard,
    /// `pad`: it is typed at the card reader.
    #[error("the card needs its PIN")]
    PinNeeded { pad: bool },
    /// `last`: one more wrong PIN locks the card.
    #[error("wrong PIN")]
    WrongPin { last: bool },
    #[error("the PIN of the card is locked")]
    PinLocked,
    #[error("the card has no key for this")]
    NoKey,
    /// The name of a PKCS#11 error.
    #[error("the card failed: {0}")]
    Card(String),
    /// The addresses nobody can encrypt to yet.
    #[error("no certificate for {}", .0.join(", "))]
    NoCertificate(Vec<String>),
    #[error("the card has no certificate for the address of the sender")]
    NoOwnCertificate,
    /// A file the user chose.
    #[error("not a certificate for encrypted mail")]
    BadCertificate,
    #[error("an encrypted mail cannot have hidden recipients")]
    Bcc,
    #[error("broken S/MIME message")]
    Broken,
    #[error("unsupported S/MIME message")]
    Unsupported,
}

impl SmimeError {
    /// For the window, and for a log: it names no address.
    pub fn code(&self) -> String {
        match self {
            Self::NoModule => "no-module".into(),
            Self::BadModule => "bad-module".into(),
            Self::NoCard => "no-card".into(),
            Self::PinNeeded { pad: false } => "pin".into(),
            Self::PinNeeded { pad: true } => "pin-pad".into(),
            Self::WrongPin { last: false } => "wrong-pin".into(),
            Self::WrongPin { last: true } => "last-pin".into(),
            Self::PinLocked => "pin-locked".into(),
            Self::NoKey => "no-key".into(),
            Self::Card(name) => format!("card:{name}"),
            Self::NoCertificate(_) => "no-certificate".into(),
            Self::NoOwnCertificate => "no-own-certificate".into(),
            Self::BadCertificate => "bad-certificate".into(),
            Self::Bcc => "bcc".into(),
            Self::Broken => "broken".into(),
            Self::Unsupported => "unsupported".into(),
        }
    }
}

/// What a mail, or what was in one, is.
#[derive(Debug)]
pub enum Found {
    Plain,
    Encrypted(Box<Enveloped>),
    Signed(Box<SignedPart>),
}

#[derive(Debug)]
pub struct SignedPart {
    /// What was signed: headers of a MIME part, and its content.
    pub entity: Vec<u8>,
    pub signer: Result<Cert>,
    /// All that came with the signature.
    pub certs: Vec<Cert>,
    /// The signature is an attachment, and any program shows the text.
    pub clear: bool,
}

/// Looks at the outermost layer of a mail.
pub fn find(raw: &[u8]) -> Result<Found> {
    catch_unwind(AssertUnwindSafe(|| find_inner(raw))).unwrap_or(Err(SmimeError::Broken))
}

fn find_inner(raw: &[u8]) -> Result<Found> {
    let Some(headers) = MessageParser::default().parse_headers(raw) else {
        return Ok(Found::Plain);
    };
    let Some(ct) = headers.content_type() else {
        return Ok(Found::Plain);
    };
    let sub = ct.subtype().unwrap_or_default().to_ascii_lowercase();
    let kind = format!("{}/{sub}", ct.ctype().to_ascii_lowercase());
    let named = || {
        headers
            .root_part()
            .attachment_name()
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".p7m"))
    };
    match kind.as_str() {
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => {}
        "application/octet-stream" if named() => {}
        "multipart/signed" => {
            let protocol = ct.attribute("protocol").unwrap_or_default();
            let ours = [
                "application/pkcs7-signature",
                "application/x-pkcs7-signature",
            ];
            if !ours.iter().any(|p| protocol.eq_ignore_ascii_case(p)) {
                // OpenPGP.
                return Ok(Found::Plain);
            }
            let boundary = ct.attribute("boundary").ok_or(SmimeError::Broken)?;
            let (entity, signature) = split(raw, boundary).ok_or(SmimeError::Broken)?;
            let entity = with_crlf(entity);
            let part = decoded(signature).ok_or(SmimeError::Broken)?;
            let Content::Signed(s) = cms::read(&part)? else {
                return Err(SmimeError::Broken);
            };
            return Ok(Found::Signed(Box::new(SignedPart {
                signer: s.signer_of(&entity).cloned(),
                entity,
                certs: s.certs,
                clear: true,
            })));
        }
        _ => return Ok(Found::Plain),
    }
    match cms::read(&decoded(raw).ok_or(SmimeError::Broken)?)? {
        Content::Enveloped(e) => Ok(Found::Encrypted(Box::new(e))),
        Content::Signed(mut s) => {
            // Without it: a message that only carries certificates.
            let entity = s.content.take().ok_or(SmimeError::Unsupported)?;
            Ok(Found::Signed(Box::new(SignedPart {
                signer: s.signer_of(&entity).cloned(),
                entity,
                certs: s.certs,
                clear: false,
            })))
        }
    }
}

/// The content of a message with a single part.
fn decoded(raw: &[u8]) -> Option<Vec<u8>> {
    let msg = MessageParser::default().parse(raw)?;
    Some(msg.root_part().decoded().into_owned())
}

/// The two parts of a `multipart/signed`, byte for byte. With more parts
/// there would be something that nobody signed.
fn split<'a>(raw: &'a [u8], boundary: &str) -> Option<(&'a [u8], &'a [u8])> {
    let delimiter = [b"--", boundary.as_bytes()].concat();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    let mut closed = false;
    for line in raw.split_inclusive(|b| *b == b'\n') {
        let (start, end) = (at, at + line.len());
        at = end;
        let Some(rest) = line.strip_prefix(delimiter.as_slice()) else {
            continue;
        };
        let rest = rest.trim_ascii_end();
        if closed || !(rest.is_empty() || rest == b"--") {
            continue;
        }
        closed = rest == b"--";
        marks.push((start, end));
    }
    let [(_, first), (first_end, second), (second_end, _)] = marks[..] else {
        return None;
    };
    closed.then_some(())?;
    let cut = |start: usize, end: usize| {
        let part = raw.get(start..end)?;
        let part = part.strip_suffix(b"\n")?;
        Some(part.strip_suffix(b"\r").unwrap_or(part))
    };
    Some((cut(first, first_end)?, cut(second, second_end)?))
}

/// Every line end as CRLF, the way it was signed.
fn with_crlf(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + b.len() / 40);
    let mut last = 0;
    for &c in b {
        if c == b'\n' && last != b'\r' {
            out.push(b'\r');
        }
        out.push(c);
        last = c;
    }
    out
}

/// What is in a signed mail whose text only S/MIME shows; `None` for all
/// other mail. Does not check the signature.
pub(crate) fn unwrapped(raw: &[u8]) -> Option<Vec<u8>> {
    let mut inner: Option<Vec<u8>> = None;
    for _ in 0..MAX_LAYERS {
        match find(inner.as_deref().unwrap_or(raw)) {
            Ok(Found::Signed(s)) if !s.clear => inner = Some(s.entity),
            _ => break,
        }
    }
    inner
}

/// Signed, encrypted, and signed again is the most anyone sends.
const MAX_LAYERS: usize = 5;

/// A mail after its card opened it.
pub struct Opened {
    /// The part that was encrypted. It has no `From` and no `Subject`.
    pub entity: Vec<u8>,
    pub parsed: ParsedMessage,
    pub signed: Option<Box<SignedPart>>,
}

/// The key of the content, from one of the recipients.
pub type Unwrap<'a> = dyn FnMut(&[Recipient]) -> Result<Zeroizing<Vec<u8>>> + 'a;

/// Decrypts a mail. A signature counts only inside the encryption: one
/// around it says nothing about who wrote the text.
pub fn open(raw: &[u8], unwrap: &mut Unwrap<'_>) -> Result<Opened> {
    let mut entity: Option<Vec<u8>> = None;
    let mut signed = None;
    let mut encrypted = false;
    for _ in 0..MAX_LAYERS {
        match find(entity.as_deref().unwrap_or(raw))? {
            Found::Plain => break,
            Found::Encrypted(e) => {
                encrypted = true;
                signed = None;
                if e.recipients.is_empty() {
                    return Err(SmimeError::Unsupported);
                }
                entity = Some(e.decrypt(&unwrap(&e.recipients)?)?);
            }
            Found::Signed(mut s) => {
                entity = Some(std::mem::take(&mut s.entity));
                signed = Some(s);
            }
        }
    }
    let Some(entity) = entity.filter(|_| encrypted) else {
        return Err(SmimeError::Broken);
    };
    Ok(Opened {
        parsed: mime::parse(&entity),
        entity,
        signed,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// The system or the user trusts the certificate, and it is the sender's.
    Good,
    /// The text is as it was signed, but nobody vouches for the signer.
    UnknownIssuer,
    /// The certificate is for another address than the one in `From`.
    OtherSender,
    /// The text was changed, or the signature is broken.
    Broken,
    /// Signed in a way that cannot be checked.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub trust: Trust,
    /// From the certificate; empty if there is none to show.
    pub name: String,
    pub email: String,
    pub issuer: String,
}

/// What to say about a signature on a mail `from` this address. `known`: the
/// user said that this certificate is the sender's.
pub fn judge(
    part: &SignedPart,
    from: Option<&str>,
    at: i64,
    roots: &Roots,
    known: impl Fn(&Cert) -> bool,
) -> Signature {
    let cert = match &part.signer {
        Ok(cert) => cert,
        Err(e) => {
            return Signature {
                trust: match e {
                    SmimeError::Unsupported => Trust::Unsupported,
                    _ => Trust::Broken,
                },
                name: String::new(),
                email: String::new(),
                issuer: String::new(),
            };
        }
    };
    let trust = if !from.is_some_and(|a| cert.is_for(a)) {
        Trust::OtherSender
    } else if known(cert) || roots.vouch_for(cert, &part.certs, at) {
        Trust::Good
    } else {
        Trust::UnknownIssuer
    };
    Signature {
        trust,
        name: cert.name.clone(),
        email: from
            .filter(|a| cert.is_for(a))
            .map(str::to_lowercase)
            .or_else(|| cert.emails.first().cloned())
            .unwrap_or_default(),
        issuer: cert.issuer_name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_signed_mail_byte_for_byte() {
        let raw = b"Content-Type: multipart/signed\r\n\r\npreamble\r\n--b\r\nA: 1\r\n\r\ntext \r\n--bc\r\n\r\n--b  \r\nsig\r\n--b--\r\nafter\r\n--b\r\n";
        let (one, two) = split(raw, "b").unwrap();
        assert_eq!(one, b"A: 1\r\n\r\ntext \r\n--bc\r\n");
        assert_eq!(two, b"sig");
    }

    #[test]
    fn a_signed_mail_with_a_third_part_or_no_end_is_broken() {
        assert!(split(b"--b\n1\n--b\n2\n--b\n3\n--b--\n", "b").is_none());
        assert!(split(b"--b\n1\n--b\n2\n--b\n3\n", "b").is_none());
        assert!(split(b"--b\n1\n--b\n2\n", "b").is_none());
        assert!(split(b"--b\n1\n--b--\n", "b").is_none());
    }

    #[test]
    fn line_ends_become_crlf_once() {
        assert_eq!(with_crlf(b"a\nb\r\nc\r\r\n\n"), b"a\r\nb\r\nc\r\r\n\r\n");
    }

    #[test]
    fn other_mail_is_plain() {
        for raw in [
            &b""[..],
            b"Subject: x\r\n\r\ntext",
            b"Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=b\r\n\r\n",
            b"Content-Type: application/octet-stream; name=a.bin\r\n\r\nx",
        ] {
            assert!(matches!(find(raw), Ok(Found::Plain)));
            assert_eq!(unwrapped(raw), None);
        }
    }

    #[test]
    fn a_broken_message_is_an_error() {
        let raw = b"Content-Type: application/pkcs7-mime\r\n\r\nnothing";
        assert!(matches!(find(raw), Err(SmimeError::Broken)));
        let raw = b"Content-Type: multipart/signed; boundary=b; protocol=\"application/pkcs7-signature\"\r\n\r\n--b\r\n";
        assert!(matches!(find(raw), Err(SmimeError::Broken)));
    }
}
