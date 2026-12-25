#![allow(dead_code)]

use roligmail_core::store::{Flags, MessageMeta, Store};
use roligmail_core::{AccountId, FolderId};
use tempfile::TempDir;

pub struct Fixture {
    pub dir: TempDir,
    pub store: Store,
    pub acct: AccountId,
    pub all_mail: FolderId,
}

/// Takes back migrations 12 to 8, for tests that build an older database.
pub const UNDO_V12_TO_V8: &str = "
    DROP TABLE smime_certs;
    ALTER TABLE drafts DROP COLUMN sign;
    ALTER TABLE drafts DROP COLUMN encrypt;
    DROP TABLE summaries;
    DROP TABLE translations;
    ALTER TABLE drafts DROP COLUMN removed;
    DROP TABLE draft_trash;
    DROP INDEX drafts_remote;
    ALTER TABLE drafts DROP COLUMN rev;
    ALTER TABLE drafts DROP COLUMN synced_rev;
    ALTER TABLE drafts DROP COLUMN from_addr;
    ALTER TABLE drafts DROP COLUMN gm_thrid;
    ALTER TABLE drafts DROP COLUMN remote_digest;
    ALTER TABLE drafts DROP COLUMN upload_mid;
    ALTER TABLE drafts DROP COLUMN upload_rev;
    ALTER TABLE drafts DROP COLUMN sync_after;
    ALTER TABLE drafts DROP COLUMN sync_attempts;
    ALTER TABLE drafts DROP COLUMN sync_error;
";

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("mail.db")).unwrap();
    let acct = store.ensure_account("user@example.com").unwrap();
    let all_mail = store.ensure_special_folder(acct, "\\All").unwrap();
    Fixture {
        dir,
        store,
        acct,
        all_mail,
    }
}

pub fn meta(msgid: u64, thrid: u64, date: i64, flags: Flags, labels: &[&str]) -> MessageMeta {
    MessageMeta {
        from_name: None,
        from_email: None,
        gm_msgid: msgid,
        gm_thrid: thrid,
        uid: msgid as u32,
        flags,
        labels: labels.iter().map(|s| s.to_string()).collect(),
        internal_date: date,
        size: 1000,
        modseq: 1,
        subject: format!("Subject {msgid}"),
        from: "Alice <alice@example.com>".into(),
        to: vec!["user@example.com".into()],
        cc: vec![],
        message_id: Some(format!("<{msgid}@example.com>")),
        in_reply_to: None,
        references: vec![],
        bodystructure: None,
    }
}
