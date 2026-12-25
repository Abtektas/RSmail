//! Signed and encrypted mail for sending (RFC 8551).

use super::cert::Cert;
use super::{Result, SmimeError, cms, with_crlf};
use base64::Engine;

/// A new mail as its headers and its content.
struct Split {
    /// For the servers and the reader: nobody can encrypt or sign these.
    outer: Vec<u8>,
    /// The MIME part: its own headers and its body.
    entity: Vec<u8>,
}

fn split(raw: &[u8]) -> Result<Split> {
    let raw = with_crlf(raw);
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or(SmimeError::Broken)?
        + 2;
    let (mut outer, mut entity) = (Vec::new(), Vec::new());
    let mut of_part = false;
    for line in raw[..end].split_inclusive(|b| *b == b'\n') {
        // A folded line goes with the header it belongs to.
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            let name = line.split(|b| *b == b':').next().unwrap_or_default();
            of_part = name.to_ascii_lowercase().starts_with(b"content-");
        }
        if of_part { &mut entity } else { &mut outer }.extend_from_slice(line);
    }
    entity.extend_from_slice(&raw[end..]);
    Ok(Split { outer, entity })
}

fn base64_lines(bytes: &[u8]) -> Vec<u8> {
    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut out = Vec::with_capacity(text.len() + text.len() / 38 + 2);
    for line in text.as_bytes().chunks(76) {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn with_mime_version(outer: Vec<u8>, entity: &[u8]) -> Vec<u8> {
    let has = outer
        .split(|b| *b == b'\n')
        .any(|l| l.to_ascii_lowercase().starts_with(b"mime-version:"));
    let version: &[u8] = if has { b"" } else { b"MIME-Version: 1.0\r\n" };
    [&outer, version, entity].concat()
}

/// The key that signs, as the card has it.
pub struct Signer<'a> {
    pub cert: &'a Cert,
    /// What goes with the signature: authorities, and the certificate that
    /// answers are to be encrypted to.
    pub others: &'a [Cert],
    /// The RSA signature of a `DigestInfo`.
    pub sign: &'a dyn Fn(&[u8]) -> Result<Vec<u8>>,
}

/// `raw` signed, then encrypted for `readers` if there are any.
pub fn secure(
    raw: &[u8],
    signer: Option<&Signer<'_>>,
    readers: Option<&[&Cert]>,
    now: i64,
) -> Result<Vec<u8>> {
    let Split { outer, mut entity } = split(raw)?;
    if let Some(s) = signer {
        let signature = cms::sign(&entity, s.cert, s.others, now, s.sign)?;
        let boundary = format!("smime-{}", crate::compose::mime::random_hex());
        entity = [
            format!(
                "Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\";\r\n \
                 micalg=sha-256; boundary=\"{boundary}\"\r\n\r\n\
                 This is a signed message in MIME format.\r\n\r\n--{boundary}\r\n"
            )
            .as_bytes(),
            &entity,
            format!(
                "\r\n--{boundary}\r\n\
                 Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
                 Content-Transfer-Encoding: base64\r\n\
                 Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n"
            )
            .as_bytes(),
            &base64_lines(&signature),
            format!("\r\n--{boundary}--\r\n").as_bytes(),
        ]
        .concat();
    }
    if let Some(readers) = readers {
        let sealed = cms::encrypt(&entity, readers)?;
        entity = [
            &b"Content-Type: application/pkcs7-mime; smime-type=enveloped-data;\r\n \
               name=\"smime.p7m\"\r\n\
               Content-Transfer-Encoding: base64\r\n\
               Content-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n"[..],
            &base64_lines(&sealed),
        ]
        .concat();
    }
    Ok(with_mime_version(outer, &entity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headers_of_the_part_go_with_it() {
        let raw = b"From: a@example.com\r\nContent-Type: text/plain;\r\n charset=utf-8\r\nSubject: x\r\n y\r\n\r\nbody\r\n";
        let s = split(raw).unwrap();
        assert_eq!(s.outer, b"From: a@example.com\r\nSubject: x\r\n y\r\n");
        assert_eq!(
            s.entity,
            b"Content-Type: text/plain;\r\n charset=utf-8\r\n\r\nbody\r\n"
        );
        assert!(split(b"no end of the headers\r\n").is_err());
    }
}
