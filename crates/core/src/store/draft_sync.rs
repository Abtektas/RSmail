//! What Gmail has of each draft: the link, uploads in progress and copies
//! still to be moved to Trash. The Gmail side is in `sync::drafts`.

use super::{OutboxId, Store, drafts};
use crate::blobs::BlobHash;
use crate::compose::{Draft, DraftId, DraftSync};
use crate::{AccountId, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};

/// The draft's send is waiting or running.
const IN_OUTBOX: &str = "EXISTS (SELECT 1 FROM outbox o
     WHERE o.draft_id = drafts.id AND o.state IN ('scheduled', 'sending'))";

/// The Gmail message that holds a revision of a draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteDraft {
    pub gm_msgid: u64,
    pub gm_thrid: u64,
    /// [`crate::compose::import::digest`] of its content.
    pub digest: String,
}

/// A draft with a Gmail copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedDraft {
    pub id: DraftId,
    pub remote: RemoteDraft,
    pub in_outbox: bool,
}

/// A message with the `\Draft` label in All Mail, as last synced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftMessage {
    pub gm_msgid: u64,
    pub gm_thrid: u64,
    pub uid: u32,
    pub date: i64,
    pub raw: Option<BlobHash>,
}

/// An upload that was started and not finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpload {
    pub id: DraftId,
    /// Without angle brackets.
    pub message_id: String,
}

/// A Gmail copy due for Trash. One of the two IDs is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashDue {
    pub row: i64,
    pub gm_msgid: Option<u64>,
    pub message_id: Option<String>,
    pub attempts: u32,
}

/// Puts the Gmail copy of `id`, and an upload in progress, on the list of
/// copies to move to Trash.
pub(super) fn trash_copies(tx: &Connection, acct: AccountId, id: DraftId) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO draft_trash(account_id, gm_msgid, gm_thrid, digest)
         SELECT account_id, gm_msgid, gm_thrid, remote_digest FROM drafts
         WHERE id = ?1 AND account_id = ?2 AND gm_msgid IS NOT NULL",
        params![id.0, acct],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO draft_trash(account_id, message_id)
         SELECT account_id, upload_mid FROM drafts
         WHERE id = ?1 AND account_id = ?2 AND upload_mid IS NOT NULL",
        params![id.0, acct],
    )?;
    Ok(())
}

/// For a draft that will be encrypted: the server must not have its text.
pub(super) fn keep_local(tx: &Connection, acct: AccountId, id: DraftId) -> Result<()> {
    trash_copies(tx, acct, id)?;
    tx.execute(
        "UPDATE drafts SET gm_msgid = NULL, gm_thrid = NULL, remote_digest = NULL,
             synced_rev = 0, upload_mid = NULL, upload_rev = NULL
         WHERE id = ?1",
        [id.0],
    )?;
    Ok(())
}

fn link(tx: &Connection, id: DraftId, r: &RemoteDraft) -> Result<()> {
    tx.execute(
        "UPDATE drafts SET gm_msgid = ?2, gm_thrid = ?3, remote_digest = ?4 WHERE id = ?1",
        params![id.0, r.gm_msgid as i64, r.gm_thrid as i64, r.digest],
    )?;
    Ok(())
}

/// The row becomes a draft Gmail does not have, to be uploaded again.
fn unlink(tx: &Connection, id: DraftId, now: i64) -> Result<()> {
    tx.execute(
        "UPDATE drafts SET gm_msgid = NULL, gm_thrid = NULL, remote_digest = NULL,
             synced_rev = 0, sync_after = ?2
         WHERE id = ?1",
        params![id.0, now],
    )?;
    Ok(())
}

fn fail_upload(
    tx: &Connection,
    up: &PendingUpload,
    error: Option<&str>,
    next_at: Option<i64>,
) -> Result<()> {
    tx.execute(
        "UPDATE drafts SET upload_mid = NULL, upload_rev = NULL, sync_error = ?3,
             sync_attempts = sync_attempts + 1,
             sync_after = CASE WHEN rev = upload_rev THEN ?4 ELSE sync_after END
         WHERE id = ?1 AND upload_mid = ?2",
        params![up.id.0, up.message_id, error, next_at],
    )?;
    Ok(())
}

fn insert_linked(tx: &Connection, acct: AccountId, d: &Draft, r: &RemoteDraft) -> Result<DraftId> {
    let id = drafts::insert(tx, acct, d)?;
    link(tx, id, r)?;
    tx.execute("UPDATE drafts SET synced_rev = rev WHERE id = ?1", [id.0])?;
    Ok(id)
}

impl Store {
    pub fn draft_sync(&self, acct: AccountId, id: DraftId) -> Result<DraftSync> {
        Ok(self
            .conn
            .query_row(
                "SELECT gm_msgid IS NOT NULL OR upload_mid IS NOT NULL, rev = synced_rev,
                        sync_error
                 FROM drafts WHERE id = ?1 AND account_id = ?2",
                params![id.0, acct],
                |r| {
                    Ok(DraftSync {
                        in_gmail: r.get(0)?,
                        synced: r.get(1)?,
                        error: r.get(2)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// The draft linked to the Gmail message `gm_msgid`.
    pub fn draft_of_message(&self, acct: AccountId, gm_msgid: u64) -> Result<Option<DraftId>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT id FROM drafts
                     WHERE account_id = ?1 AND gm_msgid = ?2 AND NOT {IN_OUTBOX}"
                ),
                params![acct, gm_msgid as i64],
                |r| r.get(0).map(DraftId),
            )
            .optional()?)
    }

    // ---- Uploads ----

    /// The panel closed: upload its last content now.
    pub fn upload_draft_now(&mut self, acct: AccountId, id: DraftId, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET sync_after = ?3
             WHERE id = ?1 AND account_id = ?2 AND rev > synced_rev",
            params![id.0, acct, now],
        )?;
        Ok(())
    }

    /// At start: every draft Gmail does not have in full is due, also one
    /// whose panel was open when the app quit.
    pub fn resume_uploads(&mut self, acct: AccountId, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET sync_after = ?2 WHERE account_id = ?1 AND rev > synced_rev",
            params![acct, now],
        )?;
        Ok(())
    }

    pub fn due_uploads(&self, acct: AccountId, now: i64) -> Result<Vec<DraftId>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id FROM drafts
             WHERE account_id = ?1 AND rev > synced_rev AND upload_mid IS NULL
               AND sync_after <= ?2 AND NOT encrypt AND NOT {IN_OUTBOX}
             ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![acct, now], |r| r.get(0).map(DraftId))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// When the next upload or move to Trash is due, if any.
    pub fn next_draft_sync_at(&self, acct: AccountId) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT MIN(at) FROM (
                     SELECT sync_after AS at FROM drafts
                     WHERE account_id = ?1 AND rev > synced_rev AND NOT encrypt AND NOT {IN_OUTBOX}
                     UNION ALL
                     SELECT next_attempt_at FROM draft_trash WHERE account_id = ?1)"
            ),
            [acct],
            |r| r.get(0),
        )?)
    }

    /// Notes that revision `rev` is about to be appended as `message_id`
    /// (without angle brackets). False if the draft changed, is being sent
    /// or has another upload in progress: then nothing may be appended.
    pub fn start_upload(&mut self, id: DraftId, rev: i64, message_id: &str) -> Result<bool> {
        Ok(self.conn.execute(
            &format!(
                "UPDATE drafts SET upload_mid = ?3, upload_rev = ?2
                 WHERE id = ?1 AND rev = ?2 AND upload_mid IS NULL AND NOT encrypt
                   AND NOT {IN_OUTBOX}"
            ),
            params![id.0, rev, message_id],
        )? == 1)
    }

    /// The upload is in Gmail as `remote`: links it and puts the copy it
    /// replaces on the Trash list. If the draft is gone or no longer waits
    /// for this upload, the new copy itself goes on that list.
    pub fn finish_upload(
        &mut self,
        acct: AccountId,
        up: &PendingUpload,
        remote: &RemoteDraft,
    ) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        let waiting = tx
            .prepare("SELECT 1 FROM drafts WHERE id = ?1 AND account_id = ?2 AND upload_mid = ?3")?
            .exists(params![up.id.0, acct, up.message_id])?;
        if waiting {
            tx.execute(
                "INSERT OR IGNORE INTO draft_trash(account_id, gm_msgid, gm_thrid, digest)
                 SELECT account_id, gm_msgid, gm_thrid, remote_digest FROM drafts
                 WHERE id = ?1 AND gm_msgid IS NOT NULL AND gm_msgid <> ?2",
                params![up.id.0, remote.gm_msgid as i64],
            )?;
            link(&tx, up.id, remote)?;
            tx.execute(
                "UPDATE drafts SET synced_rev = upload_rev, upload_mid = NULL, upload_rev = NULL,
                     sync_attempts = 0, sync_error = NULL
                 WHERE id = ?1",
                [up.id.0],
            )?;
        } else {
            tx.execute(
                "INSERT OR IGNORE INTO draft_trash(account_id, gm_msgid, gm_thrid, digest)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    acct,
                    remote.gm_msgid as i64,
                    remote.gm_thrid as i64,
                    remote.digest
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The upload was not found in Gmail: the draft goes again at `next_at`
    /// under a new Message-ID. A copy that shows up later is due for Trash.
    pub fn give_up_upload(&mut self, up: &PendingUpload, next_at: i64) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        tx.execute(
            "INSERT OR IGNORE INTO draft_trash(account_id, message_id)
             SELECT account_id, upload_mid FROM drafts WHERE id = ?1 AND upload_mid = ?2",
            params![up.id.0, up.message_id],
        )?;
        fail_upload(&tx, up, None, Some(next_at))?;
        tx.commit()?;
        Ok(())
    }

    /// Gmail refused the upload: the draft waits until `next_at` to go
    /// again, or for the next edit if that is `None`.
    pub fn fail_upload(
        &mut self,
        up: &PendingUpload,
        error: Option<&str>,
        next_at: Option<i64>,
    ) -> Result<()> {
        fail_upload(&self.conn, up, error, next_at)
    }

    /// The draft cannot be uploaded as it is; the next edit tries again.
    pub fn refuse_upload(&mut self, id: DraftId, rev: i64, error: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET sync_error = ?3, sync_after = NULL WHERE id = ?1 AND rev = ?2",
            params![id.0, rev, error],
        )?;
        Ok(())
    }

    pub fn upload_attempts(&self, id: DraftId) -> Result<u32> {
        Ok(self
            .conn
            .query_row(
                "SELECT sync_attempts FROM drafts WHERE id = ?1",
                [id.0],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// Uploads cut off by a crash or a lost connection.
    pub fn pending_uploads(&self, acct: AccountId) -> Result<Vec<PendingUpload>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, upload_mid FROM drafts
             WHERE account_id = ?1 AND upload_mid IS NOT NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([acct], |r| {
            Ok(PendingUpload {
                id: DraftId(r.get(0)?),
                message_id: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- Changes made in Gmail ----

    pub fn linked_drafts(&self, acct: AccountId) -> Result<Vec<LinkedDraft>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, gm_msgid, gm_thrid, COALESCE(remote_digest, ''), {IN_OUTBOX}
             FROM drafts WHERE account_id = ?1 AND gm_msgid IS NOT NULL ORDER BY id"
        ))?;
        let rows = stmt.query_map([acct], |r| {
            Ok(LinkedDraft {
                id: DraftId(r.get(0)?),
                remote: RemoteDraft {
                    gm_msgid: r.get::<_, i64>(1)? as u64,
                    gm_thrid: r.get::<_, i64>(2)? as u64,
                    digest: r.get(3)?,
                },
                in_outbox: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether Roligmail itself is removing this message or uploading it.
    pub fn is_own_leftover(
        &self,
        acct: AccountId,
        gm_msgid: u64,
        message_id: Option<&str>,
    ) -> Result<bool> {
        let mid = message_id.map(|m| m.trim_matches(['<', '>']));
        Ok(self
            .conn
            .prepare(
                "SELECT 1 FROM draft_trash
                 WHERE account_id = ?1 AND (gm_msgid = ?2 OR message_id = ?3)
                 UNION ALL
                 SELECT 1 FROM drafts WHERE account_id = ?1 AND upload_mid = ?3",
            )?
            .exists(params![acct, gm_msgid as i64, mid])?)
    }

    /// Messages in All Mail with the `\Draft` label, newest first, without
    /// those [`Store::is_own_leftover`] names.
    pub fn draft_messages(&self, acct: AccountId) -> Result<Vec<DraftMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.gm_msgid, m.gm_thrid, m.uid, m.internal_date, m.raw_blob, m.message_id_hdr
             FROM messages m
             JOIN folders f ON f.id = m.folder_id AND f.special_use = '\\All'
             WHERE m.account_id = ?1 AND m.uid > 0
               AND EXISTS (SELECT 1 FROM message_labels ml JOIN labels l ON l.id = ml.label_id
                           WHERE ml.message_id = m.id AND l.name = '\\Draft')
             ORDER BY m.internal_date DESC, m.id DESC",
        )?;
        let rows = stmt.query_map([acct], |r| {
            Ok((
                DraftMessage {
                    gm_msgid: r.get::<_, i64>(0)? as u64,
                    gm_thrid: r.get::<_, i64>(1)? as u64,
                    uid: r.get(2)?,
                    date: r.get(3)?,
                    raw: r.get::<_, Option<String>>(4)?.map(BlobHash),
                },
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (m, message_id) = row?;
            if !self.is_own_leftover(acct, m.gm_msgid, message_id.as_deref())? {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// Adds a draft written in Gmail.
    pub fn import_draft(
        &mut self,
        acct: AccountId,
        d: &Draft,
        remote: &RemoteDraft,
    ) -> Result<DraftId> {
        let tx = super::write_tx(&mut self.conn)?;
        let id = insert_linked(&tx, acct, d, remote)?;
        tx.commit()?;
        Ok(id)
    }

    /// Gmail saved the same content under a new ID.
    pub fn relink_draft(&mut self, id: DraftId, remote: &RemoteDraft) -> Result<()> {
        link(&self.conn, id, remote)
    }

    /// Gmail's copy `old` was replaced by `remote` with other content. If
    /// the local draft has nothing Gmail did not have, it takes the new
    /// content; otherwise both are kept, the local one as a draft of its
    /// own. Nothing happens to a draft being sent: the check before the send
    /// must still see the old link. The next pull takes the edit.
    pub fn take_remote_edit(
        &mut self,
        acct: AccountId,
        id: DraftId,
        d: &Draft,
        remote: &RemoteDraft,
        now: i64,
    ) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        if in_outbox(&tx, id)? {
            return Ok(());
        }
        let clean = is_clean(&tx, id)?;
        let local = drafts::read(&tx, acct, id)?;
        match local {
            Some(local) if clean => {
                // Known only here.
                let d = Draft {
                    kind: local.kind,
                    forward_of: local.forward_of,
                    sign: local.sign,
                    ..d.clone()
                };
                drafts::write_content(&tx, id, &d)?;
                link(&tx, id, remote)?;
                tx.execute(
                    "UPDATE drafts SET rev = rev + 1, synced_rev = rev + 1 WHERE id = ?1",
                    [id.0],
                )?;
            }
            Some(_) => {
                unlink(&tx, id, now)?;
                insert_linked(&tx, acct, d, remote)?;
            }
            None => {
                insert_linked(&tx, acct, d, remote)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Gmail's copy is gone. A draft with nothing new goes too; one with
    /// local edits stays as a draft of its own, marked as removed in Gmail:
    /// it may have been sent there. One being sent is left to the
    /// check before the send.
    pub fn drop_remote_draft(&mut self, id: DraftId, now: i64) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        if in_outbox(&tx, id)? {
            return Ok(());
        }
        if is_clean(&tx, id)? {
            drafts::release_files(&tx, id, "")?;
            tx.execute("DELETE FROM drafts WHERE id = ?1", [id.0])?;
        } else {
            unlink(&tx, id, now)?;
            tx.execute("UPDATE drafts SET removed = 1 WHERE id = ?1", [id.0])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The draft changed in Gmail before its send: the send is off and the
    /// draft becomes one of its own. In one step: a send without the link
    /// would go out unchecked after a crash.
    pub fn stop_send(
        &mut self,
        send: OutboxId,
        draft: DraftId,
        reason: &str,
        now: i64,
    ) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        tx.execute(
            "UPDATE outbox SET state = 'failed', last_error = ?2 WHERE id = ?1",
            params![send.0, reason],
        )?;
        unlink(&tx, draft, now)?;
        tx.commit()?;
        Ok(())
    }

    // ---- Copies to remove ----

    pub fn due_draft_trash(&self, acct: AccountId, now: i64) -> Result<Vec<TrashDue>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, gm_msgid, message_id, attempts FROM draft_trash
             WHERE account_id = ?1 AND next_attempt_at <= ?2 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![acct, now], trash_due)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A copy due for Trash that Gmail saved again, unchanged, as `remote`:
    /// same thread, same content.
    pub fn find_replaced_trash(
        &self,
        acct: AccountId,
        remote: &RemoteDraft,
    ) -> Result<Option<TrashDue>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, gm_msgid, message_id, attempts FROM draft_trash
                 WHERE account_id = ?1 AND gm_thrid = ?2 AND digest = ?3 AND digest <> ''
                 ORDER BY id LIMIT 1",
                params![acct, remote.gm_thrid as i64, remote.digest],
                trash_due,
            )
            .optional()?)
    }

    pub fn retarget_draft_trash(&mut self, row: i64, gm_msgid: u64) -> Result<()> {
        self.conn.execute(
            "UPDATE draft_trash SET gm_msgid = ?2 WHERE id = ?1",
            params![row, gm_msgid as i64],
        )?;
        Ok(())
    }

    pub fn finish_draft_trash(&mut self, row: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM draft_trash WHERE id = ?1", [row])?;
        Ok(())
    }

    pub fn retry_draft_trash(&mut self, row: i64, next_at: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE draft_trash SET attempts = attempts + 1, next_attempt_at = ?2 WHERE id = ?1",
            params![row, next_at],
        )?;
        Ok(())
    }
}

fn trash_due(r: &Row) -> rusqlite::Result<TrashDue> {
    Ok(TrashDue {
        row: r.get(0)?,
        gm_msgid: r.get::<_, Option<i64>>(1)?.map(|v| v as u64),
        message_id: r.get(2)?,
        attempts: r.get(3)?,
    })
}

fn in_outbox(tx: &Connection, id: DraftId) -> Result<bool> {
    Ok(tx
        .prepare(&format!(
            "SELECT 1 FROM drafts WHERE id = ?1 AND {IN_OUTBOX}"
        ))?
        .exists([id.0])?)
}

/// Gmail has everything in this draft, no send is under way and no upload
/// is unaccounted for.
fn is_clean(tx: &Connection, id: DraftId) -> Result<bool> {
    Ok(tx
        .prepare(&format!(
            "SELECT 1 FROM drafts
             WHERE id = ?1 AND rev = synced_rev AND upload_mid IS NULL AND NOT {IN_OUTBOX}"
        ))?
        .exists([id.0])?)
}
