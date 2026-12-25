//! S/MIME in the mailbox: what a mail is, opening it with a card, and
//! signing and encrypting a new one.

use super::{MAX_OPENED, MailService};
use crate::compose::mime::Built;
use crate::compose::prefill::addr_key;
use crate::compose::{Draft, mime::parse_address};
use crate::gmail::{Idle, ImapOps, trusted_sender};
use crate::smime::card::{Card, Unlock};
use crate::smime::cert::{Cert, Roots};
use crate::smime::write::{Signer, secure};
use crate::smime::{self, Found, Opened, Signature, SignedPart, SmimeError, Trust};
use crate::store::KnownCert;
use crate::sync::unix_now;
use crate::{CoreError, Result};
use std::path::Path;
use std::sync::Arc;

/// The card of the user, and how to use it.
pub struct CardKey<'a> {
    pub card: &'a Card,
    /// The PKCS#11 library.
    pub module: &'a Path,
    pub unlock: Unlock,
}

/// What S/MIME says about a mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Security {
    pub encrypted: bool,
    /// Its text can be shown: it was not encrypted, or a card opened it.
    pub open: bool,
    pub signature: Option<Signature>,
    /// It cannot be read; see [`SmimeError::code`].
    pub problem: Option<String>,
}

/// Someone whose certificate is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correspondent {
    pub email: String,
    pub name: String,
    pub issuer: String,
    /// Unix seconds.
    pub until: i64,
}

impl<S> MailService<S>
where
    S: ImapOps + Idle + Send + 'static,
{
    pub(super) fn opened(&self, gm_msgid: u64) -> Option<Arc<Opened>> {
        let opened = self.opened.lock().unwrap();
        let found = opened.iter().find(|(id, _)| *id == gm_msgid);
        found.map(|(_, o)| o.clone())
    }

    /// The mail as it came.
    pub(super) fn raw(&self, gm_msgid: u64) -> Result<Vec<u8>> {
        let blob = self.lock().raw_blob(self.acct, gm_msgid)?;
        self.blobs.get(&blob.ok_or(CoreError::NotFound)?)
    }

    /// `None` for a mail without S/MIME. Its body has to be downloaded.
    pub fn security(&self, gm_msgid: u64) -> Result<Option<Security>> {
        let raw = self.raw(gm_msgid)?;
        if let Some(opened) = self.opened(gm_msgid) {
            let signature = match &opened.signed {
                Some(part) => Some(self.judge(gm_msgid, &raw, part)?),
                None => None,
            };
            return Ok(Some(Security {
                encrypted: true,
                open: true,
                signature,
                problem: None,
            }));
        }
        let mut found = Security {
            encrypted: false,
            open: true,
            signature: None,
            problem: None,
        };
        match smime::find(&raw) {
            Ok(Found::Plain) => return Ok(None),
            Ok(Found::Encrypted(_)) => {
                found.encrypted = true;
                found.open = false;
            }
            Ok(Found::Signed(part)) => found.signature = Some(self.judge(gm_msgid, &raw, &part)?),
            Err(e) => found.problem = Some(e.code()),
        }
        Ok(Some(found))
    }

    /// Checks a signature, and keeps the certificates of a good one.
    fn judge(&self, gm_msgid: u64, raw: &[u8], part: &SignedPart) -> Result<Signature> {
        let from = sender(raw);
        let known = match &from {
            Some(from) => self.lock().certs(self.acct, Some(from))?,
            None => Vec::new(),
        };
        let by_user = |c: &Cert| known.iter().any(|k| k.by_user && k.der == c.der);
        let date = self.get_message(gm_msgid)?.date.min(unix_now());
        let signature = smime::judge(part, from.as_deref(), date, Roots::system(), by_user);
        if signature.trust == Trust::Good
            && let Some(from) = from
        {
            let roots = Roots::system();
            let now = unix_now();
            for c in part
                .certs
                .iter()
                .filter(|c| c.encrypts && c.is_for(&from) && !known.iter().any(|k| k.der == c.der))
            {
                if roots.vouch_for(c, &part.certs, now) {
                    self.keep(&from, c, false)?;
                }
            }
        }
        Ok(signature)
    }

    fn keep(&self, email: &str, cert: &Cert, by_user: bool) -> Result<()> {
        let known = KnownCert {
            email: email.to_owned(),
            der: cert.der.clone(),
            by_user,
        };
        self.lock().add_cert(self.acct, &known)
    }

    /// The user says that the signer of this mail is its sender. The
    /// certificate has to be for that address.
    pub fn trust_signer(&self, gm_msgid: u64) -> Result<()> {
        let raw = self.raw(gm_msgid)?;
        let from = sender(&raw).ok_or(CoreError::NotFound)?;
        let trust = |part: &SignedPart| -> Result<()> {
            let signer = part.signer.as_ref().map_err(Clone::clone)?;
            if !signer.is_for(&from) {
                return Err(CoreError::NotFound);
            }
            self.keep(&from, signer, true)?;
            // Many have another certificate for encryption. The list is not
            // signed: only one from the same authority is the signer's too.
            let now = unix_now();
            let authorities: Vec<Vec<u8>> = part
                .certs
                .iter()
                .map(|c| c.der.clone())
                .filter(|ca| Roots::of(std::slice::from_ref(ca)).vouch_for(signer, &[], now))
                .collect();
            let roots = Roots::of(&authorities);
            for c in part.certs.iter().filter(|c| c.encrypts && c.is_for(&from)) {
                if roots.vouch_for(c, &[], now) {
                    self.keep(&from, c, true)?;
                }
            }
            Ok(())
        };
        if let Some(opened) = self.opened(gm_msgid) {
            return trust(opened.signed.as_ref().ok_or(CoreError::NotFound)?);
        }
        match smime::find(&raw)? {
            Found::Signed(part) => trust(&part),
            _ => Err(CoreError::NotFound),
        }
    }

    /// Decrypts a downloaded mail. Its text stays in memory until the app
    /// quits. Waits for the card: not for the main thread.
    pub fn open_encrypted(&self, gm_msgid: u64, key: &CardKey<'_>) -> Result<()> {
        if self.opened(gm_msgid).is_some() {
            return Ok(());
        }
        let raw = self.raw(gm_msgid)?;
        let opened = smime::open(&raw, &mut |recipients| {
            key.card.unwrap(key.module, recipients, &key.unlock)
        })?;
        let mut all = self.opened.lock().unwrap();
        all.retain(|(id, _)| *id != gm_msgid);
        all.push_front((gm_msgid, Arc::new(opened)));
        all.truncate(MAX_OPENED);
        Ok(())
    }

    /// The certificate of someone else, from a file they gave the user.
    /// Returns the addresses it is for.
    pub fn add_certificate(&self, file: &[u8]) -> Result<Vec<String>> {
        let cert = Cert::from_file(file)?;
        if !cert.encrypts || cert.emails.is_empty() || !cert.valid_at(unix_now()) {
            return Err(SmimeError::BadCertificate.into());
        }
        for email in &cert.emails {
            self.keep(email, &cert, true)?;
        }
        Ok(cert.emails)
    }

    /// Everyone that mail can be encrypted to.
    pub fn correspondents(&self) -> Result<Vec<Correspondent>> {
        let mut out: Vec<Correspondent> = Vec::new();
        let known = self.lock().certs(self.acct, None)?;
        for k in known {
            let Some(c) = Cert::read(&k.der).ok().filter(|c| c.encrypts) else {
                continue;
            };
            let new = Correspondent {
                email: k.email,
                name: c.name,
                issuer: c.issuer_name,
                until: c.not_after,
            };
            match out.last_mut().filter(|o| o.email == new.email) {
                Some(o) if o.until < new.until => *o = new,
                Some(_) => {}
                None => out.push(new),
            }
        }
        Ok(out)
    }

    pub fn forget_correspondent(&self, email: &str) -> Result<()> {
        self.lock().forget_certs(self.acct, email)
    }

    /// The certificate for mail to `address`: of those that are valid now,
    /// the one that is valid longest.
    fn cert_for(&self, address: &str, now: i64) -> Result<Option<Cert>> {
        let known = self.lock().certs(self.acct, Some(address))?;
        Ok(known
            .iter()
            .filter_map(|k| Cert::read(&k.der).ok())
            .filter(|c| c.encrypts && c.valid_at(now))
            .max_by_key(|c| c.not_after))
    }

    /// Signs and encrypts a built mail as its draft says. A draft that wants
    /// neither stays as it is; one that wants either never goes out without.
    pub(super) fn secure(
        &self,
        draft: &Draft,
        from: &str,
        built: &mut Built,
        key: Option<&CardKey<'_>>,
        now: i64,
    ) -> Result<()> {
        if !draft.sign && !draft.encrypt {
            return Ok(());
        }
        let key = key.ok_or(SmimeError::NoModule)?;
        let from = draft.from.as_deref().unwrap_or(from);
        let me = parse_address(from).ok_or(CoreError::NotFound)?.1;
        if draft.encrypt && draft.bcc.iter().any(|b| !b.trim().is_empty()) {
            // The list of keys names every reader to all the others.
            return Err(SmimeError::Bcc.into());
        }
        let mut readers = Vec::new();
        if draft.encrypt {
            let mut missing = Vec::new();
            for address in &built.envelope {
                match self.cert_for(address, now)? {
                    Some(c) => readers.push(c),
                    None if *address == addr_key(from) => {}
                    None => missing.push(address.clone()),
                }
            }
            if !missing.is_empty() {
                return Err(SmimeError::NoCertificate(missing).into());
            }
        }
        let on_card = key.card.certs(key.module)?;
        let mine = |fits: fn(&Cert) -> bool| {
            on_card
                .iter()
                .filter(|c| fits(c) && c.valid_at(now))
                // A certificate can name no address at all.
                .filter(|c| c.is_for(&me) || c.emails.is_empty())
                .max_by_key(|c| (c.is_for(&me), c.not_after))
                .ok_or(SmimeError::NoOwnCertificate)
        };
        if draft.encrypt {
            // So that the sent mail can be read too.
            let own = mine(|c| c.encrypts)?;
            if !readers.iter().any(|r| r.der == own.der) {
                readers.push(own.clone());
            }
        }
        let readers: Vec<&Cert> = readers.iter().collect();
        let readers = draft.encrypt.then_some(readers.as_slice());
        built.raw = if draft.sign {
            let cert = mine(|c| c.signs && c.kind == smime::cert::KeyKind::Rsa)?;
            let mut others: Vec<Cert> = on_card.iter().filter(|c| c.ca).cloned().collect();
            others.extend(mine(|c| c.encrypts).ok().cloned());
            let signer = Signer {
                cert,
                others: &others,
                sign: &|info| key.card.sign(key.module, cert, info, &key.unlock),
            };
            secure(&built.raw, Some(&signer), readers, now)?
        } else {
            secure(&built.raw, None, readers, now)?
        };
        Ok(())
    }
}

/// The address in `From`, if it clearly names one.
fn sender(raw: &[u8]) -> Option<String> {
    std::panic::catch_unwind(|| {
        let m = mail_parser::MessageParser::default().parse_headers(raw)?;
        trusted_sender(&m).map(|(_, address)| address)
    })
    .ok()
    .flatten()
}
