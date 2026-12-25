mod common;

use common::{UNDO_V12_TO_V8, fixture};
use roligmail_core::blobs::BlobHash;
use roligmail_core::compose::{AttachmentRef, Draft, DraftKind};
use roligmail_core::store::Store;

fn sample() -> Draft {
    Draft {
        id: None,
        kind: DraftKind::Reply,
        to: vec!["alice@example.com".into()],
        cc: vec!["Bob <bob@example.com>".into()],
        bcc: vec!["carol@example.com".into()],
        subject: "Çalışma ğüşiöç".into(),
        html: "<p>Merhaba</p>".into(),
        text: "Merhaba".into(),
        in_reply_to: Some("<a@x>".into()),
        references: Some("<r@x> <a@x>".into()),
        forward_of: Some(42),
        attachments: vec![AttachmentRef {
            blob: BlobHash("ab".repeat(32)),
            name: "rapor.pdf".into(),
            mime: "application/pdf".into(),
            size: 1234,
            content_id: Some("img1@x".into()),
        }],
        updated_at: 100,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    }
}

#[test]
fn draft_round_trip() {
    let mut f = fixture();
    let id = f.store.save_draft(f.acct, &sample()).unwrap().id;
    let got = f.store.get_draft(f.acct, id).unwrap().unwrap();
    assert_eq!(got.id, Some(id));
    assert_eq!(got.rev, 1);
    let bare = Draft {
        id: None,
        rev: 0,
        ..got
    };
    assert_eq!(bare, sample());
}

#[test]
fn save_twice_updates_same_row() {
    let mut f = fixture();
    let id = f.store.save_draft(f.acct, &sample()).unwrap().id;
    let mut d = sample();
    d.id = Some(id);
    d.rev = 1;
    d.subject = "changed".into();
    d.updated_at = 200;
    let saved = f.store.save_draft(f.acct, &d).unwrap();
    assert_eq!((saved.id, saved.rev), (id, 2));
    let all = f.store.list_drafts(f.acct).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].subject, "changed");
}

#[test]
fn unchanged_save_is_no_new_revision() {
    let mut f = fixture();
    let first = f.store.save_draft(f.acct, &sample()).unwrap();
    let mut d = f.store.get_draft(f.acct, first.id).unwrap().unwrap();
    d.updated_at = 999;
    assert_eq!(f.store.save_draft(f.acct, &d).unwrap(), first);
    let kept = f.store.get_draft(f.acct, first.id).unwrap().unwrap();
    assert_eq!(kept.updated_at, 100);
}

#[test]
fn save_from_an_old_revision_keeps_both() {
    let mut f = fixture();
    let first = f.store.save_draft(f.acct, &sample()).unwrap();
    let edit = |subject: &str| Draft {
        id: Some(first.id),
        rev: first.rev,
        subject: subject.into(),
        ..sample()
    };
    f.store.save_draft(f.acct, &edit("one")).unwrap();
    let other = f.store.save_draft(f.acct, &edit("two")).unwrap();
    assert_ne!(other.id, first.id);
    let mut subjects: Vec<_> = f.store.list_drafts(f.acct).unwrap();
    subjects.sort_by(|a, b| a.subject.cmp(&b.subject));
    let subjects: Vec<_> = subjects.into_iter().map(|d| d.subject).collect();
    assert_eq!(subjects, ["one", "two"]);
}

#[test]
fn save_after_the_row_is_gone_keeps_the_text() {
    let mut f = fixture();
    let first = f.store.save_draft(f.acct, &sample()).unwrap();
    f.store.delete_draft(f.acct, first.id, first.rev).unwrap();
    // Another draft must not get the ID the open panel still holds.
    let next = f.store.save_draft(f.acct, &sample()).unwrap();
    assert_ne!(next.id, first.id);
    let late = Draft {
        id: Some(first.id),
        rev: first.rev,
        subject: "late".into(),
        ..sample()
    };
    let saved = f.store.save_draft(f.acct, &late).unwrap();
    assert!(saved.id != first.id && saved.id != next.id);
    assert_eq!(f.store.list_drafts(f.acct).unwrap().len(), 2);
}

#[test]
fn list_newest_first() {
    let mut f = fixture();
    let mut old = sample();
    old.updated_at = 10;
    old.subject = "old".into();
    let mut new = sample();
    new.updated_at = 20;
    new.subject = "new".into();
    f.store.save_draft(f.acct, &old).unwrap();
    f.store.save_draft(f.acct, &new).unwrap();
    let subjects: Vec<_> = f
        .store
        .list_drafts(f.acct)
        .unwrap()
        .into_iter()
        .map(|d| d.subject)
        .collect();
    assert_eq!(subjects, ["new", "old"]);
}

#[test]
fn delete_removes() {
    let mut f = fixture();
    let id = f.store.save_draft(f.acct, &sample()).unwrap().id;
    f.store.delete_draft(f.acct, id, 1).unwrap();
    assert!(f.store.get_draft(f.acct, id).unwrap().is_none());
    assert!(f.store.list_drafts(f.acct).unwrap().is_empty());
}

#[test]
fn migrate_from_v3_keeps_old_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let acct = {
        let mut s = Store::open(&path).unwrap();
        s.ensure_account("user@example.com").unwrap()
    };
    // Turn the file back into a V3 database with one old-style draft.
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(UNDO_V12_TO_V8).unwrap();
        c.execute_batch(
            "DROP TABLE outbox;
             ALTER TABLE drafts DROP COLUMN kind;
             ALTER TABLE drafts DROP COLUMN \"references\";
             ALTER TABLE drafts DROP COLUMN forward_of;
             ALTER TABLE drafts DROP COLUMN attachments_json;
             ALTER TABLE drafts DROP COLUMN text;
             ALTER TABLE drafts DROP COLUMN created_at;
             DROP INDEX messages_sender_unchecked;
             ALTER TABLE messages DROP COLUMN sender_checked;
             ALTER TABLE messages DROP COLUMN from_name;
             ALTER TABLE messages DROP COLUMN from_email;
             DROP INDEX remote_cache_blob;
             ALTER TABLE remote_cache DROP COLUMN size;
             PRAGMA user_version = 3;",
        )
        .unwrap();
        c.execute(
            "INSERT INTO drafts(account_id, subject, html, to_json, updated_at)
             VALUES (?1, 'eski', '<p>x</p>', '[\"a@x.com\"]', 5)",
            [acct],
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    let all = s.list_drafts(acct).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].kind, DraftKind::New);
    assert_eq!(all[0].subject, "eski");
    assert_eq!(all[0].to, ["a@x.com"]);
    assert!(all[0].attachments.is_empty());
}
