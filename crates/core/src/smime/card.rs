//! A smart card, read through a PKCS#11 library such as the one of OpenSC.

use super::cert::Cert;
use super::cms::{Hash, Recipient, Wrap};
use super::{Result, SmimeError};
use cryptoki::context::{CInitializeArgs, CInitializeFlags, Pkcs11};
use cryptoki::error::{Error, RvError};
use cryptoki::mechanism::rsa::{PkcsMgfType, PkcsOaepParams, PkcsOaepSource};
use cryptoki::mechanism::{Mechanism, MechanismType};
use cryptoki::object::{Attribute, AttributeType, ObjectClass, ObjectHandle};
use cryptoki::session::{Session, SessionState, UserType};
use cryptoki::slot::Slot;
use cryptoki::types::AuthPin;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zeroize::Zeroizing;

/// Where OpenSC puts its library.
const USUAL: &[&str] = &[
    "/usr/lib/x86_64-linux-gnu/opensc-pkcs11.so",
    "/usr/lib/aarch64-linux-gnu/opensc-pkcs11.so",
    "/usr/lib64/opensc-pkcs11.so",
    "/usr/lib64/pkcs11/opensc-pkcs11.so",
    "/usr/lib/opensc-pkcs11.so",
    "/usr/lib/pkcs11/opensc-pkcs11.so",
    "/usr/local/lib/opensc-pkcs11.so",
    "/Library/OpenSC/lib/opensc-pkcs11.so",
    "/opt/homebrew/lib/opensc-pkcs11.so",
];

/// The library of OpenSC, if it is where it usually is.
pub fn usual_module() -> Option<PathBuf> {
    USUAL.iter().map(PathBuf::from).find(|p| p.exists())
}

/// How to unlock the card.
pub enum Unlock {
    /// Only if it already is: nobody is asked.
    No,
    /// The PIN is typed at the reader.
    Pad,
    Pin(AuthPin),
}

impl Unlock {
    pub fn pin(pin: String) -> Self {
        Unlock::Pin(AuthPin::from(pin))
    }
}

/// The cards of the computer. A card stays unlocked until it is taken out or
/// the app quits; the PIN is not kept.
#[derive(Default)]
pub struct Card(Mutex<Option<Module>>);

struct Module {
    path: PathBuf,
    // Before `library`: sessions close first.
    sessions: Vec<(Slot, Session)>,
    library: Pkcs11,
}

impl Card {
    /// The certificates on all cards. Needs no PIN.
    pub fn certs(&self, module: &Path) -> Result<Vec<Cert>> {
        self.with(module, |m| {
            let mut all = Vec::new();
            for slot in m.slots()? {
                // A slot that cannot be read must not hide the others.
                let found = m.session(slot).and_then(certs);
                all.extend(found.unwrap_or_default().into_iter().map(|(c, _)| c));
            }
            Ok(all)
        })
    }

    /// The key of the content of a mail, for the one of `recipients` that the
    /// card is.
    pub fn unwrap(
        &self,
        module: &Path,
        recipients: &[Recipient],
        unlock: &Unlock,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.with(module, |m| {
            let (session, key, r) = m.key(unlock, |c| {
                recipients.iter().find(|r| r.id.names(c)).cloned()
            })?;
            let plain = match r.wrap {
                Wrap::Pkcs1 => session.decrypt(&Mechanism::RsaPkcs, key, &r.key),
                Wrap::Oaep { hash, mask } => {
                    let params = PkcsOaepParams::new(
                        hash_type(hash),
                        mask_type(mask),
                        PkcsOaepSource::empty(),
                    );
                    session.decrypt(&Mechanism::RsaPkcsOaep(params), key, &r.key)
                }
            };
            plain.map(Zeroizing::new).map_err(failed)
        })
    }

    /// The RSA signature of a `DigestInfo` with the key of `cert`.
    pub fn sign(
        &self,
        module: &Path,
        cert: &Cert,
        info: &[u8],
        unlock: &Unlock,
    ) -> Result<Vec<u8>> {
        self.with(module, |m| {
            let (session, key, ()) = m.key(unlock, |c| (c.der == cert.der).then_some(()))?;
            let asks = session.get_attributes(key, &[AttributeType::AlwaysAuthenticate]);
            if !matches!(asks.as_deref(), Ok([Attribute::AlwaysAuthenticate(true)])) {
                return session.sign(&Mechanism::RsaPkcs, key, info).map_err(failed);
            }
            // Such a key wants the PIN for each signature.
            let pin = match unlock {
                Unlock::Pin(pin) => Some(pin),
                Unlock::Pad => None,
                Unlock::No => return Err(SmimeError::PinNeeded { pad: false }),
            };
            session
                .sign_init(&Mechanism::RsaPkcs, key)
                .and_then(|()| session.login(UserType::ContextSpecific, pin))
                .and_then(|()| session.sign_update(info))
                .and_then(|()| session.sign_final())
                .map_err(failed)
        })
    }

    /// Runs `f` with the library. If the card was changed meanwhile, once
    /// more with new sessions.
    fn with<T>(&self, path: &Path, f: impl Fn(&mut Module) -> Result<T>) -> Result<T> {
        let mut loaded = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_none_or(|m| m.path != path) {
            // The old library goes first: two of them could want one reader.
            if let Some(old) = loaded.take() {
                drop(old.sessions);
                let _ = old.library.finalize();
            }
            *loaded = Some(Module::load(path)?);
        }
        let module = loaded.as_mut().expect("loaded above");
        match f(module) {
            Err(SmimeError::Card(e)) if GONE.contains(&e.as_str()) => {
                module.sessions.clear();
                f(module)
            }
            done => done,
        }
    }
}

/// Errors of a session whose card is not there any more.
const GONE: &[&str] = &[
    "DeviceRemoved",
    "DeviceError",
    "SessionClosed",
    "SessionHandleInvalid",
    "TokenNotPresent",
    "TokenNotRecognized",
];

fn failed(e: Error) -> SmimeError {
    match e {
        Error::Pkcs11(e, _) => match e {
            RvError::PinIncorrect | RvError::PinInvalid | RvError::PinLenRange => {
                SmimeError::WrongPin { last: false }
            }
            RvError::PinLocked => SmimeError::PinLocked,
            RvError::UserNotLoggedIn => SmimeError::PinNeeded { pad: false },
            // Not the card: the mail has a broken key.
            RvError::EncryptedDataInvalid | RvError::EncryptedDataLenRange => SmimeError::Broken,
            RvError::MechanismInvalid | RvError::MechanismParamInvalid => SmimeError::Unsupported,
            // The user pressed cancel at the reader.
            RvError::FunctionCanceled => SmimeError::PinNeeded { pad: true },
            e => SmimeError::Card(format!("{e:?}")),
        },
        _ => SmimeError::BadModule,
    }
}

fn hash_type(h: Hash) -> MechanismType {
    match h {
        Hash::Sha1 => MechanismType::SHA1,
        Hash::Sha256 => MechanismType::SHA256,
        Hash::Sha384 => MechanismType::SHA384,
        Hash::Sha512 => MechanismType::SHA512,
    }
}

fn mask_type(h: Hash) -> PkcsMgfType {
    match h {
        Hash::Sha1 => PkcsMgfType::MGF1_SHA1,
        Hash::Sha256 => PkcsMgfType::MGF1_SHA256,
        Hash::Sha384 => PkcsMgfType::MGF1_SHA384,
        Hash::Sha512 => PkcsMgfType::MGF1_SHA512,
    }
}

impl Module {
    fn load(path: &Path) -> Result<Module> {
        if !path.is_absolute() || !path.exists() {
            return Err(SmimeError::NoModule);
        }
        let library = Pkcs11::new(path).map_err(|_| SmimeError::BadModule)?;
        match library.initialize(CInitializeArgs::new(CInitializeFlags::OS_LOCKING_OK)) {
            Ok(()) | Err(Error::Pkcs11(RvError::CryptokiAlreadyInitialized, _)) => {}
            Err(_) => return Err(SmimeError::BadModule),
        }
        Ok(Module {
            path: path.to_owned(),
            sessions: Vec::new(),
            library,
        })
    }

    /// The slots with a card. OpenSC has one for each PIN of a card.
    fn slots(&mut self) -> Result<Vec<Slot>> {
        let slots = self.library.get_slots_with_token().map_err(failed)?;
        self.sessions.retain(|(s, _)| slots.contains(s));
        let ready = |s: &Slot| {
            let info = self.library.get_token_info(*s);
            info.is_ok_and(|t| t.token_initialized())
        };
        let slots: Vec<Slot> = slots.into_iter().filter(ready).collect();
        if slots.is_empty() {
            return Err(SmimeError::NoCard);
        }
        Ok(slots)
    }

    fn session(&mut self, slot: Slot) -> Result<&Session> {
        let at = match self.sessions.iter().position(|(s, _)| *s == slot) {
            Some(at) => at,
            None => {
                let new = self.library.open_ro_session(slot).map_err(failed)?;
                self.sessions.push((slot, new));
                self.sessions.len() - 1
            }
        };
        Ok(&self.sessions[at].1)
    }

    /// The private key of the first certificate that `wanted` takes, on an
    /// unlocked card.
    fn key<T>(
        &mut self,
        unlock: &Unlock,
        wanted: impl Fn(&Cert) -> Option<T>,
    ) -> Result<(&Session, ObjectHandle, T)> {
        let mut problem = None;
        for slot in self.slots()? {
            let all = match self.session(slot).and_then(certs) {
                Ok(all) => all,
                Err(e) => {
                    problem = Some(e);
                    continue;
                }
            };
            let Some((id, found)) = all.into_iter().find_map(|(c, id)| Some((id, wanted(&c)?)))
            else {
                continue;
            };
            self.log_in(slot, unlock)?;
            let template = [
                Attribute::Class(ObjectClass::PRIVATE_KEY),
                Attribute::Id(id),
            ];
            let keys = self
                .session(slot)?
                .find_objects(&template)
                .map_err(failed)?;
            let key = *keys.first().ok_or(SmimeError::NoKey)?;
            return Ok((self.session(slot)?, key, found));
        }
        Err(problem.unwrap_or(SmimeError::NoKey))
    }

    fn log_in(&mut self, slot: Slot, unlock: &Unlock) -> Result<()> {
        let info = self.library.get_token_info(slot).map_err(failed)?;
        let session = self.session(slot)?;
        let state = session.get_session_info().map_err(failed)?.session_state();
        if !info.login_required() || matches!(state, SessionState::RoUser | SessionState::RwUser) {
            return Ok(());
        }
        if info.user_pin_locked() {
            return Err(SmimeError::PinLocked);
        }
        let pad = info.protected_authentication_path();
        let done = match unlock {
            Unlock::Pad if pad => session.login(UserType::User, None),
            Unlock::Pin(pin) if !pad => session.login(UserType::User, Some(pin)),
            _ => return Err(SmimeError::PinNeeded { pad }),
        };
        match done {
            Ok(()) | Err(Error::Pkcs11(RvError::UserAlreadyLoggedIn, _)) => Ok(()),
            // Never tried again without the user: a card locks after a few.
            Err(e) => Err(match failed(e) {
                SmimeError::WrongPin { .. } => {
                    let info = self.library.get_token_info(slot).map_err(failed)?;
                    if info.user_pin_locked() {
                        SmimeError::PinLocked
                    } else {
                        SmimeError::WrongPin {
                            last: info.user_pin_final_try(),
                        }
                    }
                }
                e => e,
            }),
        }
    }
}

/// The certificates of a slot, each with the id that its key has too.
fn certs(session: &Session) -> Result<Vec<(Cert, Vec<u8>)>> {
    let objects = session
        .find_objects(&[Attribute::Class(ObjectClass::CERTIFICATE)])
        .map_err(failed)?;
    let mut out = Vec::new();
    for o in objects {
        let attributes = session
            .get_attributes(o, &[AttributeType::Value, AttributeType::Id])
            .map_err(failed)?;
        let (mut der, mut id) = (Vec::new(), Vec::new());
        for a in attributes {
            match a {
                Attribute::Value(v) => der = v,
                Attribute::Id(v) => id = v,
                _ => {}
            }
        }
        if let Ok(cert) = Cert::read(&der) {
            out.push((cert, id));
        }
    }
    Ok(out)
}
