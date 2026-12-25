//! Cryptographic Message Syntax (RFC 5652, RFC 5083), as far as mail uses it.

use super::cert::{Cert, KeyKind};
use super::der::{self, CTX0, CTX1, INTEGER, NULL, OCTETS, OID, Reader, SEQUENCE, SET, value};
use super::{Result, SmimeError};
use aws_lc_rs::cipher::{
    AES_128, AES_192, AES_256, DecryptionContext, PaddedBlockDecryptingKey,
    PaddedBlockEncryptingKey, UnboundCipherKey,
};
use aws_lc_rs::iv::FixedLength;
use aws_lc_rs::{aead, digest, rsa, signature};
use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use zeroize::Zeroizing;

const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
const ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 3];
const AUTH_ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 23];

const CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 3];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 4];
const SIGNING_TIME: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 5];

/// The start of the RSA algorithms; the last byte says which.
const PKCS1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1];
const RSA: u8 = 1;
const OAEP: u8 = 7;
const MGF1: u8 = 8;
const PSS: u8 = 10;

/// `ecdsa-with-SHA2`; the last byte says which.
const ECDSA: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3];

const SHA1: &[u8] = &[0x2b, 0x0e, 3, 2, 26];
/// SHA-2; the last byte says which.
const SHA2: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2];

const AES: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1];
const TRIPLE_DES: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 3, 7];

#[derive(Debug)]
pub enum Content {
    Enveloped(Enveloped),
    Signed(Signed),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn read(algorithm: Reader<'_>) -> Result<Hash> {
        let oid = take(&mut { algorithm }, OID)?.body;
        match oid.strip_prefix(SHA2) {
            Some([1]) => Ok(Hash::Sha256),
            Some([2]) => Ok(Hash::Sha384),
            Some([3]) => Ok(Hash::Sha512),
            _ if oid == SHA1 => Ok(Hash::Sha1),
            _ => Err(SmimeError::Unsupported),
        }
    }

    fn len(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    fn of(self, data: &[u8]) -> digest::Digest {
        let algorithm = match self {
            Hash::Sha1 => &digest::SHA1_FOR_LEGACY_USE_ONLY,
            Hash::Sha256 => &digest::SHA256,
            Hash::Sha384 => &digest::SHA384,
            Hash::Sha512 => &digest::SHA512,
        };
        digest::digest(algorithm, data)
    }
}

/// How a message names a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertId {
    IssuerSerial { issuer: Vec<u8>, serial: Vec<u8> },
    KeyId(Vec<u8>),
}

impl CertId {
    fn read(r: &mut Reader<'_>) -> Result<CertId> {
        let v = r.next().ok_or(SmimeError::Broken)?;
        match v.tag {
            SEQUENCE => {
                let mut r = v.read();
                Ok(CertId::IssuerSerial {
                    issuer: take(&mut r, SEQUENCE)?.raw.to_vec(),
                    serial: take(&mut r, INTEGER)?.body.to_vec(),
                })
            }
            // `[0] IMPLICIT OCTET STRING`
            0x80 => Ok(CertId::KeyId(v.body.to_vec())),
            _ => Err(SmimeError::Unsupported),
        }
    }

    pub fn names(&self, c: &Cert) -> bool {
        match self {
            CertId::IssuerSerial { issuer, serial } => *issuer == c.issuer && *serial == c.serial,
            CertId::KeyId(id) => c.key_id.as_ref() == Some(id),
        }
    }
}

/// How the key of the content was encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    Pkcs1,
    Oaep { hash: Hash, mask: Hash },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    pub id: CertId,
    pub wrap: Wrap,
    pub key: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cipher {
    TripleDes,
    Cbc(usize),
    Gcm(usize),
}

/// Encrypted content.
#[derive(Debug)]
pub struct Enveloped {
    /// Those whose key a card with an RSA key can decrypt.
    pub recipients: Vec<Recipient>,
    cipher: Cipher,
    iv: Vec<u8>,
    data: Vec<u8>,
    /// GCM only.
    aad: Vec<u8>,
    mac: Vec<u8>,
}

fn take<'a>(r: &mut Reader<'a>, tag: u8) -> Result<der::Value<'a>> {
    r.take(tag).ok_or(SmimeError::Broken)
}

/// Reads the content of a `smime.p7m` or `smime.p7s`.
pub fn read(ber: &[u8]) -> Result<Content> {
    let bytes = der::to_der(ber).ok_or(SmimeError::Broken)?;
    let mut r = take(&mut Reader(&bytes), SEQUENCE)?.read();
    let oid = take(&mut r, OID)?.body;
    let body = take(&mut take(&mut r, CTX0)?.read(), SEQUENCE)?.read();
    match oid {
        ENVELOPED => Ok(Content::Enveloped(enveloped(body, false)?)),
        AUTH_ENVELOPED => Ok(Content::Enveloped(enveloped(body, true)?)),
        SIGNED => Ok(Content::Signed(signed(body)?)),
        _ => Err(SmimeError::Unsupported),
    }
}

/// `[0] IMPLICIT OCTET STRING`, whole or in pieces.
fn implicit_octets(v: der::Value<'_>) -> Result<Vec<u8>> {
    match v.tag {
        0x80 => Ok(v.body.to_vec()),
        CTX0 => der::pieces(v.body).ok_or(SmimeError::Broken),
        _ => Err(SmimeError::Broken),
    }
}

fn enveloped(mut r: Reader<'_>, authenticated: bool) -> Result<Enveloped> {
    take(&mut r, INTEGER)?;
    r.maybe(CTX0);
    let recipients = take(&mut r, SET)?.read();
    let recipients = recipients
        .all()
        // The others have a tag: key agreement, passwords.
        .filter(|v| v.tag == SEQUENCE)
        .filter_map(|v| recipient(v.read()).ok())
        .collect();
    let mut info = take(&mut r, SEQUENCE)?.read();
    take(&mut info, OID)?;
    let mut algorithm = take(&mut info, SEQUENCE)?.read();
    let data = implicit_octets(info.next().ok_or(SmimeError::Broken)?)?;
    let oid = take(&mut algorithm, OID)?.body;
    let cipher = match oid.strip_prefix(AES) {
        Some([2]) => Cipher::Cbc(16),
        Some([22]) => Cipher::Cbc(24),
        Some([42]) => Cipher::Cbc(32),
        Some([6]) => Cipher::Gcm(16),
        Some([26]) => Cipher::Gcm(24),
        Some([46]) => Cipher::Gcm(32),
        _ if oid == TRIPLE_DES => Cipher::TripleDes,
        _ => return Err(SmimeError::Unsupported),
    };
    let gcm = matches!(cipher, Cipher::Gcm(_));
    if gcm != authenticated {
        return Err(SmimeError::Broken);
    }
    let (mut aad, mut mac) = (Vec::new(), Vec::new());
    let iv = if gcm {
        let mut p = take(&mut algorithm, SEQUENCE)?.read();
        if let Some(attributes) = r.maybe(CTX1) {
            aad = value(SET, &[attributes.body]);
        }
        mac = take(&mut r, OCTETS)?.body.to_vec();
        take(&mut p, OCTETS)?.body.to_vec()
    } else {
        take(&mut algorithm, OCTETS)?.body.to_vec()
    };
    Ok(Enveloped {
        recipients,
        cipher,
        iv,
        data,
        aad,
        mac,
    })
}

fn recipient(mut r: Reader<'_>) -> Result<Recipient> {
    take(&mut r, INTEGER)?;
    let id = CertId::read(&mut r)?;
    let mut algorithm = take(&mut r, SEQUENCE)?.read();
    let wrap = match take(&mut algorithm, OID)?.body.strip_prefix(PKCS1) {
        Some([RSA]) => Wrap::Pkcs1,
        Some([OAEP]) => oaep(algorithm)?,
        _ => return Err(SmimeError::Unsupported),
    };
    let key = take(&mut r, OCTETS)?.body.to_vec();
    Ok(Recipient { id, wrap, key })
}

/// `RSAES-OAEP-params`: what is not there is SHA-1.
fn oaep(mut algorithm: Reader<'_>) -> Result<Wrap> {
    let (mut hash, mut mask) = (Hash::Sha1, Hash::Sha1);
    if let Some(p) = algorithm.maybe(SEQUENCE) {
        let mut p = p.read();
        if let Some(h) = p.maybe(CTX0) {
            hash = Hash::read(take(&mut h.read(), SEQUENCE)?.read())?;
        }
        if let Some(m) = p.maybe(CTX1) {
            let mut m = take(&mut m.read(), SEQUENCE)?.read();
            if take(&mut m, OID)?.body.strip_prefix(PKCS1) != Some(&[MGF1]) {
                return Err(SmimeError::Unsupported);
            }
            mask = Hash::read(take(&mut m, SEQUENCE)?.read())?;
        }
        // A label of its own: nobody uses one.
        if !p.0.is_empty() {
            return Err(SmimeError::Unsupported);
        }
    }
    Ok(Wrap::Oaep { hash, mask })
}

impl Enveloped {
    /// The content, with the key that a recipient's card gave.
    pub fn decrypt(&self, key: &[u8]) -> Result<Vec<u8>> {
        let broken = |_| SmimeError::Broken;
        let mut data = self.data.clone();
        let plain = match self.cipher {
            Cipher::TripleDes => {
                let len = cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, &self.iv)
                    .map_err(|_| SmimeError::Broken)?
                    .decrypt_padded::<Pkcs7>(&mut data)
                    .map_err(|_| SmimeError::Broken)?
                    .len();
                data.truncate(len);
                return Ok(data);
            }
            Cipher::Cbc(size) => {
                if key.len() != size {
                    return Err(SmimeError::Broken);
                }
                let algorithm = match size {
                    16 => &AES_128,
                    24 => &AES_192,
                    _ => &AES_256,
                };
                let iv: [u8; 16] = self.iv[..].try_into().map_err(|_| SmimeError::Broken)?;
                let key = UnboundCipherKey::new(algorithm, key).map_err(broken)?;
                PaddedBlockDecryptingKey::cbc_pkcs7(key)
                    .and_then(|k| {
                        k.decrypt(&mut data, DecryptionContext::Iv128(FixedLength::from(iv)))
                    })
                    .map_err(broken)?
            }
            Cipher::Gcm(size) => {
                if key.len() != size {
                    return Err(SmimeError::Broken);
                }
                let algorithm = match size {
                    16 => &aead::AES_128_GCM,
                    24 => &aead::AES_192_GCM,
                    _ => &aead::AES_256_GCM,
                };
                // Shorter tags are allowed, but nobody writes them.
                if self.mac.len() != 16 {
                    return Err(SmimeError::Unsupported);
                }
                data.extend_from_slice(&self.mac);
                let nonce = aead::Nonce::try_assume_unique_for_key(&self.iv).map_err(broken)?;
                let key = aead::UnboundKey::new(algorithm, key).map_err(broken)?;
                aead::LessSafeKey::new(key)
                    .open_in_place(nonce, aead::Aad::from(&self.aad), &mut data)
                    .map_err(broken)?
            }
        };
        let len = plain.len();
        data.truncate(len);
        Ok(data)
    }
}

/// Signed content.
#[derive(Debug)]
pub struct Signed {
    /// `None`: it stands beside the signature.
    pub content: Option<Vec<u8>>,
    pub certs: Vec<Cert>,
    signers: Vec<Signer>,
}

#[derive(Debug)]
struct Signer {
    id: CertId,
    hash: Hash,
    /// The signed attributes as a SET, the way they were signed.
    attributes: Vec<u8>,
    algorithm: Vec<u8>,
    signature: Vec<u8>,
}

fn signed(mut r: Reader<'_>) -> Result<Signed> {
    take(&mut r, INTEGER)?;
    take(&mut r, SET)?;
    let mut info = take(&mut r, SEQUENCE)?.read();
    take(&mut info, OID)?;
    let content = match info.maybe(CTX0) {
        Some(c) => Some(take(&mut c.read(), OCTETS)?.body.to_vec()),
        None => None,
    };
    let certs = r.maybe(CTX0).map_or(Vec::new(), |set| {
        set.read()
            .all()
            .filter(|v| v.tag == SEQUENCE)
            .filter_map(|v| Cert::read(v.raw).ok())
            .collect()
    });
    r.maybe(CTX1);
    let signers = take(&mut r, SET)?.read();
    let signers = signers
        .all()
        .filter_map(|v| signer(v.read()).ok())
        .collect();
    Ok(Signed {
        content,
        certs,
        signers,
    })
}

fn signer(mut r: Reader<'_>) -> Result<Signer> {
    take(&mut r, INTEGER)?;
    let id = CertId::read(&mut r)?;
    let hash = Hash::read(take(&mut r, SEQUENCE)?.read())?;
    // S/MIME always has them. A signature over the bare content could be
    // taken from another message whose attributes are that content.
    let attributes = value(SET, &[take(&mut r, CTX0)?.body]);
    let algorithm = take(&mut r, SEQUENCE)?.body.to_vec();
    let signature = take(&mut r, OCTETS)?.body.to_vec();
    Ok(Signer {
        id,
        hash,
        attributes,
        algorithm,
        signature,
    })
}

impl Signed {
    /// The certificate of whoever signed exactly `content`.
    pub fn signer_of(&self, content: &[u8]) -> Result<&Cert> {
        // More than one signer is so rare that nothing would show it well.
        let [s] = self.signers.as_slice() else {
            return Err(SmimeError::Unsupported);
        };
        let cert = self
            .certs
            .iter()
            .find(|c| s.id.names(c))
            .ok_or(SmimeError::Broken)?;
        s.check(cert, content)?;
        Ok(cert)
    }
}

impl Signer {
    fn attribute(&self, oid: &[u8]) -> Result<der::Value<'_>> {
        let mut found = take(&mut Reader(&self.attributes), SET)?
            .read()
            .all()
            .filter_map(|a| {
                let mut a = a.read();
                (a.take(OID)?.body == oid).then(|| a.take(SET))?
            });
        let (Some(set), None) = (found.next(), found.next()) else {
            return Err(SmimeError::Broken);
        };
        let mut values = set.read();
        let v = values.next().ok_or(SmimeError::Broken)?;
        values.0.is_empty().then_some(v).ok_or(SmimeError::Broken)
    }

    fn check(&self, cert: &Cert, content: &[u8]) -> Result<()> {
        // Two contents with the same SHA-1 can be made.
        if self.hash == Hash::Sha1 {
            return Err(SmimeError::Unsupported);
        }
        if self.attribute(CONTENT_TYPE)?.body != DATA
            || self.attribute(MESSAGE_DIGEST)?.body != self.hash.of(content).as_ref()
        {
            return Err(SmimeError::Broken);
        }
        let mut algorithm = Reader(&self.algorithm);
        let oid = take(&mut algorithm, OID)?.body;
        if oid.strip_prefix(PKCS1) == Some(&[PSS]) && salt_len(algorithm) != Some(self.hash.len()) {
            // Not wrong, but the library takes only a salt as long as the hash.
            return Err(SmimeError::Unsupported);
        }
        let algorithm: &dyn signature::VerificationAlgorithm =
            match (cert.kind, oid.strip_prefix(PKCS1), self.hash) {
                (KeyKind::Rsa, Some([PSS]), Hash::Sha256) => &signature::RSA_PSS_2048_8192_SHA256,
                (KeyKind::Rsa, Some([PSS]), Hash::Sha384) => &signature::RSA_PSS_2048_8192_SHA384,
                (KeyKind::Rsa, Some([PSS]), Hash::Sha512) => &signature::RSA_PSS_2048_8192_SHA512,
                (KeyKind::Rsa, Some([RSA | 11]), Hash::Sha256) => {
                    &signature::RSA_PKCS1_2048_8192_SHA256
                }
                (KeyKind::Rsa, Some([RSA | 12]), Hash::Sha384) => {
                    &signature::RSA_PKCS1_2048_8192_SHA384
                }
                (KeyKind::Rsa, Some([RSA | 13]), Hash::Sha512) => {
                    &signature::RSA_PKCS1_2048_8192_SHA512
                }
                _ if !oid.starts_with(ECDSA) => return Err(SmimeError::Unsupported),
                (KeyKind::P256, _, Hash::Sha256) => &signature::ECDSA_P256_SHA256_ASN1,
                (KeyKind::P256, _, Hash::Sha384) => &signature::ECDSA_P256_SHA384_ASN1,
                (KeyKind::P384, _, Hash::Sha256) => &signature::ECDSA_P384_SHA256_ASN1,
                (KeyKind::P384, _, Hash::Sha384) => &signature::ECDSA_P384_SHA384_ASN1,
                (KeyKind::P521, _, Hash::Sha512) => &signature::ECDSA_P521_SHA512_ASN1,
                _ => return Err(SmimeError::Unsupported),
            };
        signature::UnparsedPublicKey::new(algorithm, &cert.key)
            .verify(&self.attributes, &self.signature)
            .map_err(|_| SmimeError::Broken)
    }
}

/// The length of the salt in `RSASSA-PSS-params`.
fn salt_len(mut algorithm: Reader<'_>) -> Option<usize> {
    let params = algorithm.take(SEQUENCE)?.read();
    let salt = params.all().find(|v| v.tag == 0xa2)?;
    match salt.read().take(INTEGER)?.body {
        [n] => Some(usize::from(*n)),
        _ => None,
    }
}

fn oid(prefix: &[u8], last: &[u8]) -> Vec<u8> {
    value(OID, &[prefix, last])
}

fn issuer_serial(c: &Cert) -> Vec<u8> {
    value(SEQUENCE, &[&c.issuer, &value(INTEGER, &[&c.serial])])
}

fn wrapped(kind: &[u8], body: &[u8]) -> Vec<u8> {
    value(SEQUENCE, &[&oid(kind, &[]), &value(CTX0, &[body])])
}

/// Encrypts `content` for the owners of `certs`: AES-256 in CBC mode and RSA
/// with the old padding, which every mail program can read.
pub fn encrypt(content: &[u8], certs: &[&Cert]) -> Result<Vec<u8>> {
    let failed = |_| SmimeError::Unsupported;
    let mut key = Zeroizing::new([0u8; 32]);
    aws_lc_rs::rand::fill(&mut key[..]).map_err(failed)?;
    let mut data = content.to_vec();
    let iv = {
        let k = UnboundCipherKey::new(&AES_256, &key[..]).map_err(failed)?;
        let context = PaddedBlockEncryptingKey::cbc_pkcs7(k)
            .and_then(|k| k.encrypt(&mut data))
            .map_err(failed)?;
        <&[u8]>::try_from(&context).map_err(failed)?.to_vec()
    };
    let null = value(NULL, &[]);
    let rsa_encryption = value(SEQUENCE, &[&oid(PKCS1, &[RSA]), &null]);
    let mut recipients = Vec::new();
    for c in certs {
        if c.kind != KeyKind::Rsa {
            return Err(SmimeError::Unsupported);
        }
        let public = rsa::PublicEncryptingKey::from_der(&c.spki)
            .map_err(|_| SmimeError::Unsupported)
            .and_then(|k| rsa::Pkcs1PublicEncryptingKey::new(k).map_err(failed))?;
        let mut out = vec![0; public.ciphertext_size()];
        let sealed = public.encrypt(&key[..], &mut out).map_err(failed)?;
        recipients.push(value(
            SEQUENCE,
            &[
                &value(INTEGER, &[&[0]]),
                &issuer_serial(c),
                &rsa_encryption,
                &value(OCTETS, &[sealed]),
            ],
        ));
    }
    // DER wants the values of a SET in order.
    recipients.sort();
    let algorithm = value(SEQUENCE, &[&oid(AES, &[42]), &value(OCTETS, &[&iv])]);
    let info = value(
        SEQUENCE,
        &[&oid(DATA, &[]), &algorithm, &value(0x80, &[&data])],
    );
    let body = value(
        SEQUENCE,
        &[
            &value(INTEGER, &[&[0]]),
            &value(SET, &[&recipients.concat()]),
            &info,
        ],
    );
    Ok(wrapped(ENVELOPED, &body))
}

/// The signature of `content`, to stand beside it. `sign` gets a SHA-256
/// `DigestInfo` and gives the RSA signature of it.
pub fn sign(
    content: &[u8],
    signer: &Cert,
    others: &[Cert],
    at: i64,
    sign: impl FnOnce(&[u8]) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    if signer.kind != KeyKind::Rsa {
        return Err(SmimeError::Unsupported);
    }
    let null = value(NULL, &[]);
    let sha256 = value(SEQUENCE, &[&oid(SHA2, &[1]), &null]);
    let attribute = |kind: &[u8], v: &[u8]| value(SEQUENCE, &[&oid(kind, &[]), &value(SET, &[v])]);
    let mut attributes = [
        attribute(CONTENT_TYPE, &oid(DATA, &[])),
        attribute(SIGNING_TIME, &time(at)),
        attribute(
            MESSAGE_DIGEST,
            &value(OCTETS, &[Hash::Sha256.of(content).as_ref()]),
        ),
    ];
    attributes.sort();
    let attributes = attributes.concat();
    let digest = Hash::Sha256.of(&value(SET, &[&attributes]));
    let info = value(SEQUENCE, &[&sha256, &value(OCTETS, &[digest.as_ref()])]);
    let signature = sign(&info)?;
    let signer_info = value(
        SEQUENCE,
        &[
            &value(INTEGER, &[&[1]]),
            &issuer_serial(signer),
            &sha256,
            &value(CTX0, &[&attributes]),
            &value(SEQUENCE, &[&oid(PKCS1, &[RSA]), &null]),
            &value(OCTETS, &[&signature]),
        ],
    );
    let mut certs: Vec<&[u8]> = others.iter().map(|c| c.der.as_slice()).collect();
    certs.push(&signer.der);
    certs.sort();
    certs.dedup();
    let body = value(
        SEQUENCE,
        &[
            &value(INTEGER, &[&[1]]),
            &value(SET, &[&sha256]),
            &value(SEQUENCE, &[&oid(DATA, &[])]),
            &value(CTX0, &certs),
            &value(SET, &[&signer_info]),
        ],
    );
    Ok(wrapped(SIGNED, &body))
}

/// `UTCTime` up to 2049, `GeneralizedTime` after that (RFC 5652).
fn time(at: i64) -> Vec<u8> {
    let t = mail_parser::DateTime::from_timestamp(at);
    let rest = format!(
        "{:02}{:02}{:02}{:02}{:02}Z",
        t.month, t.day, t.hour, t.minute, t.second
    );
    if t.year < 2050 {
        value(0x17, &[format!("{:02}{rest}", t.year % 100).as_bytes()])
    } else {
        value(0x18, &[format!("{}{rest}", t.year).as_bytes()])
    }
}
