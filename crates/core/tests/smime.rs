//! S/MIME against OpenSSL, with a card made of software (SoftHSM). The keys
//! are made for each run. Needs `openssl` and `softhsm2-util`: without them
//! the tests do nothing, except in CI.
#![cfg(target_os = "linux")]

mod common;

use common::meta;
use cryptoki::context::{CInitializeArgs, CInitializeFlags, Pkcs11};
use cryptoki::object::{Attribute, CertificateType, ObjectClass};
use cryptoki::session::UserType;
use cryptoki::types::AuthPin;
use roligmail_core::compose::Draft;
use roligmail_core::service::{CardKey, MailService};
use roligmail_core::smime::card::{Card, Unlock};
use roligmail_core::smime::{SmimeError, Trust};
use roligmail_core::store::Flags;
use roligmail_core::testing::FakeImap;
use roligmail_core::{CoreError, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use tokio::sync::{Mutex, MutexGuard};

const PIN: &str = "4711";
const ME: &str = "user@example.com";
const ALICE: &str = "alice@example.com";
const TEXT: &str = "The secret text of this mail";

const MODULES: &[&str] = &[
    "/usr/lib/softhsm/libsofthsm2.so",
    "/usr/lib/x86_64-linux-gnu/softhsm/libsofthsm2.so",
    "/usr/lib64/pkcs11/libsofthsm2.so",
];

struct World {
    dir: tempfile::TempDir,
    module: PathBuf,
}

fn run(dir: &Path, program: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn installed(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

impl World {
    fn ssl(&self, args: &str) -> Vec<u8> {
        run(
            self.dir.path(),
            "openssl",
            &args.split(' ').collect::<Vec<_>>(),
        )
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// A key and a certificate for `email`, from the test authority.
    fn person(&self, name: &str, email: &str) {
        std::fs::write(
            self.path("ext"),
            format!(
                "keyUsage=critical,digitalSignature,keyEncipherment\n\
                 extendedKeyUsage=emailProtection\nsubjectAltName=email:{email}\n\
                 subjectKeyIdentifier=hash\nauthorityKeyIdentifier=keyid\n"
            ),
        )
        .unwrap();
        self.ssl(&format!(
            "req -newkey rsa:2048 -nodes -keyout {name}.key -out {name}.csr -subj /CN={name}"
        ));
        self.ssl(&format!(
            "x509 -req -in {name}.csr -CA ca.crt -CAkey ca.key -days 30 -extfile ext -out {name}.crt"
        ));
    }

    fn new(module: PathBuf) -> World {
        let w = World {
            dir: tempfile::tempdir().unwrap(),
            module,
        };
        w.ssl("req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.crt -days 30 -subj /CN=Test-CA");
        w.person("me", ME);
        w.person("alice", ALICE);
        w.person("bob", "bob@example.com");
        w.ssl("x509 -in me.crt -outform DER -out me.der");
        w.ssl("pkcs8 -topk8 -nocrypt -in me.key -out me.p8");
        std::fs::create_dir(w.path("tokens")).unwrap();
        let conf = w.path("softhsm2.conf");
        std::fs::write(
            &conf,
            format!("directories.tokendir = {}\n", w.path("tokens").display()),
        )
        .unwrap();
        // SAFETY: once, before any other thread of this test reads the
        // environment: all of them wait for `world`.
        unsafe { std::env::set_var("SOFTHSM2_CONF", &conf) };
        let hsm = |args: &[&str]| run(w.dir.path(), "softhsm2-util", args);
        #[rustfmt::skip]
        hsm(&["--init-token", "--free", "--label", "card", "--pin", PIN, "--so-pin", "12345678"]);
        #[rustfmt::skip]
        hsm(&["--import", "me.p8", "--token", "card", "--label", "me", "--id", "01", "--pin", PIN]);
        let lib = Pkcs11::new(&w.module).unwrap();
        lib.initialize(CInitializeArgs::new(CInitializeFlags::OS_LOCKING_OK))
            .unwrap();
        let slot = lib
            .get_slots_with_token()
            .unwrap()
            .into_iter()
            .find(|s| lib.get_token_info(*s).unwrap().label() == "card")
            .unwrap();
        let s = lib.open_rw_session(slot).unwrap();
        s.login(UserType::User, Some(&AuthPin::from(PIN.to_owned())))
            .unwrap();
        s.create_object(&[
            Attribute::Class(ObjectClass::CERTIFICATE),
            Attribute::CertificateType(CertificateType::X_509),
            Attribute::Token(true),
            Attribute::Private(false),
            Attribute::Id(vec![1]),
            Attribute::Subject(vec![0x30, 0]),
            Attribute::Value(std::fs::read(w.path("me.der")).unwrap()),
        ])
        .unwrap();
        s.close().unwrap();
        w
    }

    fn key<'a>(&'a self, card: &'a Card, pin: Option<&str>) -> CardKey<'a> {
        CardKey {
            card,
            module: &self.module,
            unlock: pin.map_or(Unlock::No, |p| Unlock::pin(p.to_owned())),
        }
    }
}

/// A card is unlocked for the whole process: one test at a time.
async fn world() -> Option<MutexGuard<'static, World>> {
    static WORLD: OnceLock<Option<Mutex<World>>> = OnceLock::new();
    let world = WORLD.get_or_init(|| {
        let module = MODULES.iter().map(PathBuf::from).find(|p| p.exists());
        let ready = module.filter(|_| installed("openssl") && installed("softhsm2-util"));
        assert!(
            ready.is_some() || std::env::var_os("CI").is_none(),
            "openssl or SoftHSM is missing"
        );
        Some(Mutex::new(World::new(ready?)))
    });
    Some(world.as_ref()?.lock().await)
}

/// The part that the tests encrypt and sign.
fn part(text: &str) -> String {
    format!(
        "Content-Type: multipart/mixed; boundary=in\r\n\r\n--in\r\n\
         Content-Type: text/html\r\n\r\n<p>{text}</p><img src=\"https://example.com/a.png\">\r\n--in\r\n\
         Content-Type: text/plain; name=a.txt\r\n\
         Content-Disposition: attachment; filename=a.txt\r\n\r\nfile\r\n--in--\r\n"
    )
}

fn mail(from: &str, entity: &[u8]) -> Vec<u8> {
    let headers = format!(
        "From: Alice <{from}>\r\nTo: {ME}\r\nSubject: Subject\r\nMessage-ID: <1@example.com>\r\n"
    );
    [headers.as_bytes(), entity].concat()
}

struct Boxed {
    dir: tempfile::TempDir,
    svc: MailService<FakeImap>,
}

/// A mailbox with `mails`, numbered from 1.
async fn mailbox(mails: &[Vec<u8>]) -> Boxed {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeImap::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for (i, raw) in mails.iter().enumerate() {
        let n = i as u64 + 1;
        fake.add(meta(n, n, now, Flags::empty(), &["\\Inbox"]));
        fake.set_raw(n as u32, raw.clone());
    }
    let shared = fake.clone();
    let svc = MailService::with_connector(dir.path(), ME, move || {
        let c = shared.clone();
        async move { Ok::<_, CoreError>(c) }
    })
    .unwrap();
    svc.sync_once().await.unwrap();
    for n in 1..=mails.len() {
        svc.get_message_body(n as u64).await.unwrap();
    }
    Boxed { dir, svc }
}

fn smime<T: std::fmt::Debug>(r: Result<T>) -> SmimeError {
    match r.unwrap_err() {
        CoreError::Smime(e) => e,
        e => panic!("{e:?}"),
    }
}

/// Whether `needle` is in a file under `dir`.
fn on_disk(dir: &Path, needle: &str) -> bool {
    std::fs::read_dir(dir).unwrap().flatten().any(|e| {
        let path = e.path();
        if path.is_dir() {
            return on_disk(&path, needle);
        }
        let bytes = std::fs::read(&path).unwrap();
        let bytes = zstd::decode_all(&bytes[..]).unwrap_or(bytes);
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    })
}

#[tokio::test]
async fn a_card_opens_what_openssl_encrypted() {
    let Some(w) = world().await else { return };
    std::fs::write(w.path("in"), part(TEXT)).unwrap();
    let mails: Vec<Vec<u8>> = [
        "-aes256 me.crt",
        "-aes-128-cbc bob.crt me.crt",
        "-des3 me.crt",
        "-aes-256-gcm me.crt",
        "-aes256 -keyid me.crt",
        "-aes256 -stream -indef me.crt",
        "-aes256 -recip me.crt -keyopt rsa_padding_mode:oaep",
    ]
    .iter()
    .map(|how| mail(ALICE, &w.ssl(&format!("cms -encrypt -binary -in in {how}"))))
    .collect();
    let b = mailbox(&mails).await;
    let card = Card::default();

    let locked = b.svc.security(1).unwrap().unwrap();
    assert!(locked.encrypted && !locked.open);
    let no_pin = b.svc.open_encrypted(1, &w.key(&card, None));
    assert_eq!(smime(no_pin), SmimeError::PinNeeded { pad: false });
    let wrong = b.svc.open_encrypted(1, &w.key(&card, Some("0000")));
    assert_eq!(smime(wrong), SmimeError::WrongPin { last: false });

    for n in 1..=mails.len() as u64 {
        // The PIN once: the card stays unlocked.
        let pin = (n == 1).then_some(PIN);
        b.svc
            .open_encrypted(n, &w.key(&card, pin))
            .unwrap_or_else(|e| panic!("mail {n}: {e:?}"));
        let body = b.svc.cached_body(n).unwrap().unwrap();
        assert!(body.html.unwrap().contains(TEXT), "mail {n}");
        let file = body.parts.iter().find(|p| p.filename.is_some()).unwrap();
        assert_eq!(b.svc.attachment(n, file.idx).unwrap().1, b"file");
        let s = b.svc.security(n).unwrap().unwrap();
        assert!(s.encrypted && s.open && s.signature.is_none());
        // Never, also when the user asks: it could carry the text away.
        let page = b.svc.render_message(n, false, true).unwrap().unwrap();
        assert!(page.html.contains(TEXT) && !page.html.contains("/remote/"));
        assert!(b.svc.remote_image(n, 0).await.is_err());
        assert_eq!(b.svc.message_language(n).unwrap(), None);
    }
    let answer = b.svc.new_reply(1, false, 0).await.unwrap();
    assert!(answer.encrypt && answer.html.contains(TEXT));
    assert_eq!(b.svc.new_forward(1, 0).await.unwrap().attachments.len(), 1);
    assert!(!on_disk(b.dir.path(), TEXT));
}

#[tokio::test]
async fn a_mail_for_someone_else_stays_closed() {
    let Some(w) = world().await else { return };
    std::fs::write(w.path("in"), part(TEXT)).unwrap();
    let b = mailbox(&[mail(ALICE, &w.ssl("cms -encrypt -binary -in in bob.crt"))]).await;
    let card = Card::default();
    let key = w.key(&card, Some(PIN));
    assert_eq!(smime(b.svc.open_encrypted(1, &key)), SmimeError::NoKey);
    let gone = CardKey {
        module: Path::new("/nowhere/opensc-pkcs11.so"),
        ..key
    };
    assert_eq!(smime(b.svc.open_encrypted(1, &gone)), SmimeError::NoModule);
}

#[tokio::test]
async fn signatures_are_checked() {
    let Some(w) = world().await else { return };
    std::fs::write(w.path("in"), part(TEXT)).unwrap();
    let sign = "cms -sign -binary -in in -signer alice.crt -inkey alice.key";
    let clear = w.ssl(sign);
    let changed = String::from_utf8(clear.clone())
        .unwrap()
        .replace("secret text", "public text")
        .into_bytes();
    let inside = w.ssl(&format!("{sign} -nodetach"));
    std::fs::write(w.path("signed"), &clear).unwrap();
    let both = w.ssl("cms -encrypt -binary -aes256 -in signed me.crt");
    let b = mailbox(&[
        mail(ALICE, &clear),
        mail(ALICE, &changed),
        mail("mallory@example.com", &clear),
        mail(ALICE, &inside),
        mail(ALICE, &both),
        mail(ALICE, &w.ssl(&format!("{sign} -md sha1"))),
        mail(
            ALICE,
            &w.ssl(&format!(
                "{sign} -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:32"
            )),
        ),
        mail(
            ALICE,
            &w.ssl(&format!(
                "{sign} -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:40"
            )),
        ),
    ])
    .await;
    let trust = |n: u64| {
        let s = b.svc.security(n).unwrap().unwrap();
        s.signature.unwrap().trust
    };
    // Nobody knows the test authority.
    assert_eq!(trust(1), Trust::UnknownIssuer);
    assert_eq!(trust(2), Trust::Broken);
    assert_eq!(trust(3), Trust::OtherSender);
    assert_eq!(trust(4), Trust::UnknownIssuer);
    assert_eq!(trust(6), Trust::Unsupported);
    assert_eq!(trust(7), Trust::UnknownIssuer);
    assert_eq!(trust(8), Trust::Unsupported);
    for n in [1, 4] {
        let body = b.svc.cached_body(n).unwrap().unwrap();
        assert!(body.html.unwrap().contains(TEXT));
    }
    // Text inside a signature can be found, like that of any other mail.
    assert!(b.svc.correspondents().unwrap().is_empty());

    assert!(b.svc.trust_signer(2).is_err());
    assert!(b.svc.trust_signer(3).is_err());
    b.svc.trust_signer(1).unwrap();
    assert_eq!(trust(1), Trust::Good);
    assert_eq!(trust(2), Trust::Broken);
    assert_eq!(trust(3), Trust::OtherSender);
    let known = b.svc.correspondents().unwrap();
    assert_eq!(known.len(), 1);
    assert_eq!(
        (known[0].email.as_str(), known[0].name.as_str()),
        (ALICE, "alice")
    );

    let card = Card::default();
    let key = w.key(&card, Some(PIN));
    b.svc.open_encrypted(5, &key).unwrap();
    assert_eq!(trust(5), Trust::Good);
    let body = b.svc.cached_body(5).unwrap().unwrap();
    assert_eq!(body.parts.len(), 1, "the signature is no attachment");

    b.svc.forget_correspondent(ALICE).unwrap();
    assert_eq!(trust(1), Trust::UnknownIssuer);
}

#[tokio::test]
async fn openssl_reads_what_the_card_signed_and_encrypted() {
    let Some(w) = world().await else { return };
    let b = mailbox(&[]).await;
    let card = Card::default();
    let draft = |sign, encrypt| Draft {
        to: vec![format!("Alice <{ALICE}>")],
        subject: "Subject".into(),
        html: format!("<p>{TEXT} – ä</p>"),
        sign,
        encrypt,
        ..Default::default()
    };
    let send = |d: Draft, pin| -> Result<Vec<u8>> {
        let saved = b.svc.save_draft(d)?;
        let out = b
            .svc
            .send_with(saved.id, saved.rev, false, 60, Some(&w.key(&card, pin)))?;
        let db = rusqlite::Connection::open(b.dir.path().join("mail.db")).unwrap();
        let blob: String = db
            .query_row("SELECT raw_blob FROM outbox WHERE id = ?1", [out.0], |r| {
                r.get(0)
            })
            .unwrap();
        let blobs = roligmail_core::blobs::BlobStore::new(b.dir.path().join("blobs"));
        blobs.get(&roligmail_core::blobs::BlobHash(blob))
    };

    let missing = send(draft(false, true), None);
    assert_eq!(
        smime(missing),
        SmimeError::NoCertificate(vec![ALICE.into()])
    );
    let alice = std::fs::read(w.path("alice.crt")).unwrap();
    assert_eq!(b.svc.add_certificate(&alice).unwrap(), [ALICE]);
    let ca = std::fs::read(w.path("ca.crt")).unwrap();
    assert_eq!(
        smime(b.svc.add_certificate(&ca)),
        SmimeError::BadCertificate
    );

    let hidden = Draft {
        bcc: vec!["bob@example.com".into()],
        ..draft(false, true)
    };
    assert_eq!(smime(send(hidden, None)), SmimeError::Bcc);
    // Without a card it does not go out at all.
    let saved = b.svc.save_draft(draft(false, true)).unwrap();
    let plain = b.svc.send(saved.id, saved.rev, false, 60);
    assert_eq!(smime(plain), SmimeError::NoModule);

    // Encryption alone needs no PIN, a signature does.
    let locked = send(draft(true, true), None);
    assert_eq!(smime(locked), SmimeError::PinNeeded { pad: false });
    for (sign, encrypt) in [(false, true), (true, false), (true, true)] {
        let raw = send(draft(sign, encrypt), Some(PIN)).unwrap();
        let head = String::from_utf8_lossy(&raw).into_owned();
        assert!(head.starts_with("From: ") && head.contains("\r\nSubject: Subject\r\n"));
        assert_eq!(head.contains(TEXT), !encrypt);
        std::fs::write(w.path("out"), &raw).unwrap();
        if encrypt {
            for who in ["alice", "me"] {
                let plain = w.ssl(&format!(
                    "cms -decrypt -in out -recip {who}.crt -inkey {who}.key"
                ));
                std::fs::write(w.path("plain"), plain).unwrap();
            }
        } else {
            std::fs::copy(w.path("out"), w.path("plain")).unwrap();
        }
        if sign {
            w.ssl("cms -verify -in plain -CAfile ca.crt -purpose smimesign -out plain2");
            std::fs::rename(w.path("plain2"), w.path("plain")).unwrap();
        }
        let plain = std::fs::read_to_string(w.path("plain")).unwrap();
        assert!(plain.starts_with("Content-Type: multipart/alternative"));
        assert!(plain.contains(TEXT));

        // And Roligmail reads its own.
        let again = mailbox(&[raw]).await;
        let s = again.svc.security(1).unwrap().unwrap();
        assert_eq!(s.encrypted, encrypt);
        if encrypt {
            again
                .svc
                .open_encrypted(1, &w.key(&card, Some(PIN)))
                .unwrap();
        }
        let s = again.svc.security(1).unwrap().unwrap();
        assert_eq!(
            s.signature.map(|s| s.trust),
            sign.then_some(Trust::UnknownIssuer)
        );
    }
}
