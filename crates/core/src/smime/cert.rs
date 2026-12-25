//! What S/MIME needs of a certificate, and whom to believe.

use super::{Result, SmimeError};
use std::sync::OnceLock;
use tokio_rustls::rustls::pki_types::{CertificateDer, TrustAnchor, UnixTime};
use x509_parser::prelude::*;

/// `id-kp-emailProtection`, as the content of an OID.
const EMAIL_PROTECTION: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Rsa,
    P256,
    P384,
    P521,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cert {
    pub der: Vec<u8>,
    /// The name of the issuer as it stands in the certificate.
    pub issuer: Vec<u8>,
    pub serial: Vec<u8>,
    pub key_id: Option<Vec<u8>>,
    /// The common name, or another part of the subject.
    pub name: String,
    pub issuer_name: String,
    /// In lower case.
    pub emails: Vec<String>,
    pub not_before: i64,
    pub not_after: i64,
    pub kind: KeyKind,
    /// `SubjectPublicKeyInfo`.
    pub spki: Vec<u8>,
    /// The key inside [`Self::spki`].
    pub key: Vec<u8>,
    /// It is of an authority.
    pub ca: bool,
    /// Mail may be signed with it.
    pub signs: bool,
    /// Mail may be encrypted to it.
    pub encrypts: bool,
}

impl Cert {
    pub fn read(der: &[u8]) -> Result<Cert> {
        let (rest, c) = X509Certificate::from_der(der).map_err(|_| SmimeError::Broken)?;
        let der = &der[..der.len() - rest.len()];
        let key = c.public_key();
        let curve = key
            .algorithm
            .parameters
            .as_ref()
            .and_then(|p| p.as_oid().ok())
            .map(|o| o.to_id_string());
        let kind = match (
            key.algorithm.algorithm.to_id_string().as_str(),
            curve.as_deref(),
        ) {
            ("1.2.840.113549.1.1.1", _) => KeyKind::Rsa,
            ("1.2.840.10045.2.1", Some("1.2.840.10045.3.1.7")) => KeyKind::P256,
            ("1.2.840.10045.2.1", Some("1.3.132.0.34")) => KeyKind::P384,
            ("1.2.840.10045.2.1", Some("1.3.132.0.35")) => KeyKind::P521,
            _ => KeyKind::Other,
        };
        let mut emails: Vec<String> = Vec::new();
        if let Ok(Some(san)) = c.subject_alternative_name() {
            emails.extend(san.value.general_names.iter().filter_map(|n| match n {
                GeneralName::RFC822Name(a) => Some((*a).to_owned()),
                _ => None,
            }));
        }
        emails.extend(
            c.subject()
                .iter_email()
                .filter_map(|e| e.as_str().ok().map(str::to_owned)),
        );
        for e in &mut emails {
            *e = e.trim().to_lowercase();
        }
        emails.sort();
        emails.dedup();
        // Without the extension a key may do everything (RFC 5280).
        let usage = c.key_usage().ok().flatten().map(|u| *u.value);
        let purposes = c.extended_key_usage().ok().flatten();
        let for_mail = purposes.is_none_or(|p| p.value.email_protection || p.value.any);
        let ca = c.is_ca();
        let key_id = c
            .extensions()
            .iter()
            .find_map(|e| match e.parsed_extension() {
                ParsedExtension::SubjectKeyIdentifier(id) => Some(id.0.to_vec()),
                _ => None,
            });
        Ok(Cert {
            issuer: c.issuer().as_raw().to_vec(),
            serial: c.tbs_certificate.raw_serial().to_vec(),
            key_id,
            name: name(c.subject()),
            issuer_name: name(c.issuer()),
            emails,
            not_before: c.validity().not_before.timestamp(),
            not_after: c.validity().not_after.timestamp(),
            kind,
            spki: key.raw.to_vec(),
            key: key.subject_public_key.data.to_vec(),
            ca,
            signs: for_mail
                && !ca
                && usage
                    .as_ref()
                    .is_none_or(|u| u.digital_signature() || u.non_repudiation()),
            encrypts: for_mail
                && !ca
                && kind == KeyKind::Rsa
                && usage.as_ref().is_none_or(|u| u.key_encipherment()),
            der: der.to_vec(),
        })
    }

    /// A file with a certificate: DER, or PEM with other text around it.
    pub fn from_file(bytes: &[u8]) -> Result<Cert> {
        if bytes.starts_with(&[0x30]) {
            return Cert::read(bytes);
        }
        let pem = Pem::iter_from_buffer(bytes)
            .filter_map(|p| p.ok())
            .find(|p| p.label == "CERTIFICATE")
            .ok_or(SmimeError::Broken)?;
        Cert::read(&pem.contents)
    }

    pub fn valid_at(&self, at: i64) -> bool {
        (self.not_before..=self.not_after).contains(&at)
    }

    pub fn is_for(&self, address: &str) -> bool {
        self.emails.iter().any(|e| *e == address.to_lowercase())
    }
}

/// How a person knows this name: the common name, else the whole of it.
fn name(n: &X509Name<'_>) -> String {
    let text = n
        .iter_common_name()
        .filter_map(|c| c.as_str().ok())
        .find(|c| !c.trim().is_empty())
        .map_or_else(|| n.to_string(), str::to_owned);
    text.chars()
        .filter(|c| !crate::mime::is_deceptive(*c))
        .take(200)
        .collect()
}

/// The authorities that certificates are checked against.
pub struct Roots(Vec<CertificateDer<'static>>);

impl Roots {
    /// Those that the system trusts, read once.
    pub fn system() -> &'static Roots {
        static ROOTS: OnceLock<Roots> = OnceLock::new();
        ROOTS.get_or_init(|| Roots(rustls_native_certs::load_native_certs().certs))
    }

    pub fn of(ders: &[Vec<u8>]) -> Roots {
        Roots(ders.iter().cloned().map(CertificateDer::from).collect())
    }

    /// Whether `cert` leads to one of these over `others`, for mail, at `at`.
    /// Does not ask whether it was revoked.
    pub fn vouch_for(&self, cert: &Cert, others: &[Cert], at: i64) -> bool {
        let der = CertificateDer::from(cert.der.as_slice());
        let Ok(end) = webpki::EndEntityCert::try_from(&der) else {
            return false;
        };
        let anchors: Vec<TrustAnchor<'_>> = self
            .0
            .iter()
            .filter_map(|r| webpki::anchor_from_trusted_cert(r).ok())
            .collect();
        let others: Vec<CertificateDer<'_>> = others
            .iter()
            .map(|c| CertificateDer::from(c.der.as_slice()))
            .collect();
        let at = std::time::Duration::from_secs(at.max(0) as u64);
        end.verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &anchors,
            &others,
            UnixTime::since_unix_epoch(at),
            webpki::KeyUsage::required_if_present(EMAIL_PROTECTION),
            None,
            None,
        )
        .is_ok()
    }
}
