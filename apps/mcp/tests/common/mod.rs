//! A synthetic mailbox in a temporary data directory.

// Each test file uses its own part of this.
#![allow(dead_code)]

use roligmail_core::blobs::BlobStore;
use roligmail_core::mime;
use roligmail_core::store::{Flags, MessageMeta, Store};
use roligmail_core::{AccountId, FolderId};

pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub store: Store,
    pub acct: AccountId,
    pub all: FolderId,
    pub junk: FolderId,
    pub trash: FolderId,
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("mail.db")).unwrap();
    let acct = store.ensure_account("me@example.test").unwrap();
    let all = store.ensure_special_folder(acct, "\\All").unwrap();
    let junk = store.ensure_special_folder(acct, "\\Junk").unwrap();
    let trash = store.ensure_special_folder(acct, "\\Trash").unwrap();
    Fixture {
        dir,
        store,
        acct,
        all,
        junk,
        trash,
    }
}

pub fn meta(id: u64, thrid: u64, subject: &str) -> MessageMeta {
    MessageMeta {
        gm_msgid: id,
        gm_thrid: thrid,
        uid: id as u32,
        flags: Flags::empty(),
        labels: Vec::new(),
        internal_date: 1_767_000_000 + id as i64,
        size: 100,
        modseq: 1,
        subject: subject.into(),
        from: "Ann <ann@example.test>".into(),
        from_name: Some("Ann".into()),
        from_email: Some("ann@example.test".into()),
        to: vec!["me@example.test".into()],
        cc: Vec::new(),
        message_id: None,
        in_reply_to: None,
        references: Vec::new(),
        bodystructure: None,
    }
}

impl Fixture {
    pub fn add(&mut self, folder: FolderId, m: MessageMeta) {
        self.store.upsert_messages(self.acct, folder, &[m]).unwrap();
    }

    /// Records `raw` as the downloaded message `id`.
    pub fn body(&mut self, id: u64, raw: &str) {
        let blobs = BlobStore::new(self.dir.path().join("blobs"));
        let hash = blobs.put(raw.as_bytes()).unwrap();
        let parsed = mime::parse(raw.as_bytes());
        self.store
            .store_body(self.acct, id, &hash, raw.len() as u64, &parsed)
            .unwrap();
    }
}

pub const WITH_ATTACHMENT: &str = "From: Ann <ann@example.test>\r\nSubject: Report\r\n\
    MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
    --b\r\nContent-Type: text/plain\r\n\r\nThe report is attached.\r\n\
    --b\r\nContent-Type: application/pdf\r\n\
    Content-Disposition: attachment; filename=\"q3.pdf\"\r\n\r\nPDFDATA\r\n--b--\r\n";
