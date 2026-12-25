//! The file of a raw mail goes when the mail is deleted forever, and only then.

mod common;

use common::{Fixture, fixture, meta};
use roligmail_core::blobs::{BlobHash, BlobStore};
use roligmail_core::compose::mime::Built;
use roligmail_core::compose::{AttachmentRef, Draft, DraftId, DraftKind, mime::build};
use roligmail_core::mime;

use roligmail_core::store::{Action, Flags, Scope};
use std::fs::File;
use std::time::{Duration, SystemTime};

const RAW: &[u8] = b"Subject: a\r\n\r\nsecret";

struct Env {
    f: Fixture,
    blobs: BlobStore,
}

/// Mail 1 is in Trash and mail 2 in All Mail, with these raw bytes.
fn env(one: &[u8], two: &[u8]) -> (Env, BlobHash, BlobHash) {
    let mut f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let trash = f.store.ensure_special_folder(f.acct, "\\Trash").unwrap();
    let mut hashes = Vec::new();
    for (id, folder, raw) in [(1, trash, one), (2, f.all_mail, two)] {
        let mut m = meta(id, id, 1, Flags::empty(), &[]);
        m.message_id = Some(format!("<{id}@example.com>"));
        f.store.upsert_messages(f.acct, folder, &[m]).unwrap();
        let hash = blobs.put(raw).unwrap();
        f.store
            .store_body(f.acct, id, &hash, raw.len() as u64, &mime::parse(raw))
            .unwrap();
        hashes.push(hash);
    }
    let two = hashes.pop().unwrap();
    (Env { f, blobs }, hashes.pop().unwrap(), two)
}

impl Env {
    fn delete_forever(&mut self) {
        self.f
            .store
            .apply_action(self.f.acct, 1, Scope::Trash, Action::DeleteForever)
            .unwrap();
    }

    fn clean(&mut self) -> u32 {
        self.f.store.remove_unused_blobs(&self.blobs).unwrap()
    }

    /// As if the file was attached two days ago.
    fn age(&self, h: &BlobHash) {
        let path = self.f.dir.path().join("blobs");
        let path = path.join(&h.0[..2]).join(&h.0[2..4]).join(&h.0);
        let then = SystemTime::now() - Duration::from_secs(48 * 3600);
        File::open(path).unwrap().set_modified(then).unwrap();
    }

    fn attach(&self, bytes: &[u8]) -> AttachmentRef {
        AttachmentRef {
            blob: self.blobs.put(bytes).unwrap(),
            name: "a.txt".into(),
            mime: "text/plain".into(),
            size: bytes.len() as u64,
            content_id: None,
        }
    }

    fn draft(&mut self, attachments: Vec<AttachmentRef>) -> (Draft, DraftId) {
        let d = Draft {
            id: None,
            kind: DraftKind::New,
            to: vec!["alice@example.com".into()],
            cc: vec![],
            bcc: vec![],
            subject: "Hi".into(),
            html: "<p>hi</p>".into(),
            text: String::new(),
            in_reply_to: None,
            references: None,
            forward_of: None,
            attachments,
            updated_at: 1,
            from: None,
            rev: 0,
            removed: false,
            sign: false,
            encrypt: false,
        };
        let id = self.f.store.save_draft(self.f.acct, &d).unwrap().id;
        (d, id)
    }
}

#[test]
fn delete_forever_removes_the_file() {
    let (mut e, one, two) = env(RAW, b"Subject: b\r\n\r\nc");
    assert_eq!(e.clean(), 0);
    e.delete_forever();
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&one));
    assert!(e.blobs.exists(&two), "the other mail keeps its file");
    assert_eq!(e.clean(), 0);
}

#[test]
fn a_file_that_another_mail_shares_stays() {
    let (mut e, one, _) = env(RAW, RAW);
    e.delete_forever();
    assert_eq!(e.clean(), 0);
    assert!(e.blobs.exists(&one));
}

#[test]
fn a_file_that_a_draft_attaches_stays_until_the_draft_goes() {
    let (mut e, one, _) = env(RAW, b"Subject: b\r\n\r\nc");
    let (_, draft) = e.draft(vec![AttachmentRef {
        blob: one.clone(),
        name: "mail.eml".into(),
        mime: "message/rfc822".into(),
        size: RAW.len() as u64,
        content_id: None,
    }]);
    e.delete_forever();
    assert_eq!(e.clean(), 0);
    assert!(e.blobs.exists(&one));
    e.f.store.delete_draft(e.f.acct, draft, 1).unwrap();
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&one));
}

#[test]
fn a_file_goes_a_day_after_the_last_draft_let_it_go() {
    let (mut e, _, _) = env(RAW, b"Subject: b\r\n\r\nc");
    let (a, b) = (e.attach(b"one"), e.attach(b"two"));
    let (d, id) = e.draft(vec![a.clone(), b.clone()]);
    let (_, other) = e.draft(vec![b.clone()]);
    e.age(&a.blob);
    e.age(&b.blob);
    assert_eq!(e.clean(), 0);

    // Taken out of the draft, then attached again before that is saved.
    let without = Draft {
        id: Some(id),
        rev: 1,
        attachments: vec![b.clone()],
        ..d
    };
    e.f.store.save_draft(e.f.acct, &without).unwrap();
    e.attach(b"one");
    assert_eq!(e.clean(), 0);
    e.age(&a.blob);
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&a.blob));

    e.f.store.delete_draft(e.f.acct, id, 2).unwrap();
    assert_eq!(e.clean(), 0, "the other draft has it");
    e.f.store.delete_draft(e.f.acct, other, 1).unwrap();
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&b.blob));
}

#[test]
fn the_files_of_a_sent_mail_go_but_not_one_that_is_also_a_mail() {
    let (mut e, one, _) = env(RAW, b"Subject: b\r\n\r\nc");
    let (file, mail) = (e.attach(b"one"), e.attach(RAW));
    assert_eq!(mail.blob, one);
    let (d, id) = e.draft(vec![file.clone(), mail]);
    let built = build(&d, "me@example.com", &e.blobs, 0).unwrap();
    let raw = e.blobs.put(&built.raw).unwrap();
    let send =
        e.f.store
            .enqueue_send(e.f.acct, id, 1, &built, &raw, 0)
            .unwrap();
    e.age(&file.blob);
    e.age(&one);
    assert_eq!(e.clean(), 0);
    e.f.store.finish_send(e.f.acct, send, 1).unwrap();
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&file.blob));
    assert!(e.blobs.exists(&one));
}

#[test]
fn the_copy_kept_to_send_a_mail_goes_with_it_but_not_while_it_waits() {
    let (mut e, _, _) = env(RAW, b"Subject: b\r\n\r\nc");
    let (d, draft) = e.draft(vec![]);
    let built = Built {
        message_id: "<1@example.com>".into(),
        ..build(&d, "me@example.com", &e.blobs, 0).unwrap()
    };
    let sent = e.blobs.put(&built.raw).unwrap();
    let id =
        e.f.store
            .enqueue_send(e.f.acct, draft, 1, &built, &sent, 0)
            .unwrap();
    e.delete_forever();
    assert_eq!(e.clean(), 1, "only the downloaded file");
    assert!(e.blobs.exists(&sent));
    e.f.store.finish_send(e.f.acct, id, 1).unwrap();
    assert_eq!(e.clean(), 1);
    assert!(!e.blobs.exists(&sent));
}
