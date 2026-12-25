//! The outbox: messages the user sent, waiting for their undo window or for
//! the network. A row is `scheduled`, `sending`, `sent`, `failed` or
//! `cancelled`; the draft stays until the row is `sent`.

use super::Store;
use crate::blobs::BlobHash;
use crate::compose::DraftId;
use crate::compose::mime::{Built, ComposeError};
use crate::{AccountId, CoreError, Result};
use rusqlite::params;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutboxId(pub i64);

/// A send that is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    pub id: OutboxId,
    pub draft_id: DraftId,
    pub message_id: String,
    pub raw_blob: BlobHash,
    pub rcpt: Vec<String>,
    pub attempts: u32,
}

impl Store {
    /// The user wants to send a draft that was sent or deleted in Gmail.
    pub fn allow_send(&mut self, acct: AccountId, draft: DraftId) -> Result<()> {
        self.conn.execute(
            "UPDATE drafts SET removed = 0 WHERE id = ?1 AND account_id = ?2",
            params![draft.0, acct],
        )?;
        Ok(())
    }

    /// Queues `built` (already stored as `raw_blob`) to go out at
    /// `send_after`. Fails if the draft is already waiting or being sent,
    /// or is gone (sent meanwhile), or was sent or deleted in Gmail (see
    /// [`Store::allow_send`]): one draft never goes out twice.
    pub fn enqueue_send(
        &mut self,
        acct: AccountId,
        draft: DraftId,
        rev: i64,
        built: &Built,
        raw_blob: &BlobHash,
        send_after: i64,
    ) -> Result<OutboxId> {
        let rcpt = serde_json::to_string(&built.envelope)
            .map_err(|e| CoreError::Parse(format!("outbox rcpt: {e}")))?;
        // One statement, so two processes cannot both pass the check.
        let added = self.conn.execute(
            "INSERT INTO outbox(account_id, draft_id, message_id, raw_blob, rcpt_json, state,
                                send_after)
             SELECT ?1, ?2, ?3, ?4, ?5, 'scheduled', ?6
             WHERE EXISTS (SELECT 1 FROM drafts WHERE id = ?2 AND account_id = ?1 AND rev = ?7
                             AND NOT removed)
               AND NOT EXISTS (SELECT 1 FROM outbox
                               WHERE account_id = ?1 AND draft_id = ?2
                                 AND state IN ('scheduled', 'sending'))",
            params![
                acct,
                draft.0,
                built.message_id,
                raw_blob.0,
                rcpt,
                send_after,
                rev
            ],
        )?;
        if added == 0 {
            return Err(match self.get_draft(acct, draft)? {
                Some(d) if d.rev != rev => ComposeError::Changed.into(),
                Some(d) if d.removed => ComposeError::Removed.into(),
                Some(_) => ComposeError::AlreadyQueued.into(),
                None => CoreError::NotFound,
            });
        }
        Ok(OutboxId(self.conn.last_insert_rowid()))
    }

    /// Undo: true only if `id` is a send of `acct` that had not started.
    pub fn cancel_send(&mut self, acct: AccountId, id: OutboxId) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE outbox SET state = 'cancelled'
             WHERE id = ?1 AND account_id = ?2 AND state = 'scheduled'",
            params![id.0, acct],
        )? == 1)
    }

    /// The subjects of the mails that wait to go out or are on their way.
    pub fn waiting_sends(&self, acct: AccountId) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(d.subject, '') FROM outbox o LEFT JOIN drafts d ON d.id = o.draft_id
             WHERE o.account_id = ?1 AND o.state IN ('scheduled', 'sending') ORDER BY o.id",
        )?;
        let rows = stmt.query_map([acct], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows whose undo window and backoff have passed, oldest first.
    pub fn due_sends(&self, acct: AccountId, now: i64) -> Result<Vec<OutboxRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, draft_id, message_id, raw_blob, rcpt_json, attempts FROM outbox
             WHERE account_id = ?1 AND state = 'scheduled' AND send_after <= ?2
               AND (next_attempt_at IS NULL OR next_attempt_at <= ?2)
             ORDER BY id",
        )?;
        let rows = stmt.query_map(params![acct, now], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, u32>(5)?,
            ))
        })?;
        rows.map(|r| {
            let (id, draft, mid, blob, rcpt, attempts) = r?;
            Ok(OutboxRow {
                id: OutboxId(id),
                draft_id: DraftId(draft),
                message_id: mid,
                raw_blob: BlobHash(blob),
                // Unreadable: empty, and `send_due` fails just this row.
                rcpt: serde_json::from_str(&rcpt).unwrap_or_default(),
                attempts,
            })
        })
        .collect()
    }

    /// When the next queued send is due (undo window and backoff), if any.
    pub fn next_send_at(&self, acct: AccountId) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MIN(MAX(send_after, COALESCE(next_attempt_at, 0))) FROM outbox
             WHERE account_id = ?1 AND state = 'scheduled'",
            [acct],
            |r| r.get(0),
        )?)
    }

    /// `scheduled → sending`. False if the row was cancelled or taken.
    pub fn start_send(&mut self, id: OutboxId) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE outbox SET state = 'sending' WHERE id = ?1 AND state = 'scheduled'",
            [id.0],
        )? == 1)
    }

    /// The message is in Gmail: mark the row sent and drop its draft. The
    /// draft's Gmail copy is due for Trash.
    pub fn finish_send(&mut self, acct: AccountId, id: OutboxId, now: i64) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        let draft: i64 =
            tx.query_row("SELECT draft_id FROM outbox WHERE id = ?1", [id.0], |r| {
                r.get(0)
            })?;
        super::draft_sync::trash_copies(&tx, acct, DraftId(draft))?;
        super::drafts::delete_row(&tx, acct, DraftId(draft))?;
        tx.execute(
            "UPDATE outbox SET state = 'sent', sent_at = ?2, last_error = NULL WHERE id = ?1",
            params![id.0, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Back to `scheduled` after a failed attempt, not before `next_at`.
    pub fn retry_send(&mut self, id: OutboxId, err: &str, next_at: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE outbox SET state = 'scheduled', attempts = attempts + 1, last_error = ?2,
                               next_attempt_at = ?3
             WHERE id = ?1",
            params![id.0, err, next_at],
        )?;
        Ok(())
    }

    /// Gmail refused the message for good; the draft is the user's again.
    pub fn fail_send(&mut self, id: OutboxId, err: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE outbox SET state = 'failed', last_error = ?2 WHERE id = ?1",
            params![id.0, err],
        )?;
        Ok(())
    }

    /// After a crash or quit: rows left `sending` may have gone out, so they
    /// go back with one more attempt, which makes the next run check Gmail
    /// before sending.
    pub fn requeue_sending(&mut self, acct: AccountId) -> Result<u32> {
        Ok(self.conn.execute(
            "UPDATE outbox SET state = 'scheduled', attempts = attempts + 1
             WHERE account_id = ?1 AND state = 'sending'",
            [acct],
        )? as u32)
    }
}
