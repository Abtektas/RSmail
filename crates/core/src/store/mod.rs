//! Local SQLite store: schema, message metadata, thread summaries, search.

mod certs;
mod contacts;
mod draft_sync;
mod drafts;
mod migrations;
mod ops;
mod outbox;
mod summaries;
mod threads;
mod translations;

pub use certs::KnownCert;
pub use draft_sync::{DraftMessage, LinkedDraft, PendingUpload, RemoteDraft, TrashDue};
pub use ops::*;
pub use outbox::{OutboxId, OutboxRow};
pub use threads::{Category, InboxMessage, ThreadCursor, ThreadSummary, View};

use crate::blobs::{BlobHash, BlobStore};
use crate::gmail::FlagUpdate;
use crate::mime::{Disposition, ParsedMessage, PartInfo};
use crate::search::{Place, Query, SearchHit, highlight, normalize, parse_query};
use crate::{AccountId, CoreError, FolderId, Result};
use bitflags::bitflags;
use rusqlite::types::Value;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
    params_from_iter,
};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::Path;
use std::time::Duration;

/// `refcount` of a file that a draft attached and let go.
const DRAFT_FILE: i64 = -1;
/// Such a file stays this long after it was last attached: a composer can
/// have it in a draft that is not saved yet.
const DRAFT_FILE_KEEP: Duration = Duration::from_secs(24 * 3600);

bitflags! {
    /// IMAP system flags we keep. Stored as an integer bit set.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Flags: u32 {
        const SEEN = 1;
        const FLAGGED = 1 << 1;
        const ANSWERED = 1 << 2;
        const DRAFT = 1 << 3;
    }
}

/// Header-level data of one message, as fetched from IMAP.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageMeta {
    pub gm_msgid: u64,
    pub gm_thrid: u64,
    pub uid: u32,
    pub flags: Flags,
    /// Gmail labels, system labels unescaped (`\Inbox`, `\Sent`, ...).
    pub labels: Vec<String>,
    /// Unix seconds.
    pub internal_date: i64,
    pub size: u32,
    pub modseq: u64,
    pub subject: String,
    /// Display string: `Name <addr>`, or the header text when
    /// `from_email` is `None`. Never parse an address out of it.
    pub from: String,
    pub from_name: Option<String>,
    /// Set only when `From:` clearly names one address.
    pub from_email: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub bodystructure: Option<String>,
}

/// Who a message is from.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sender {
    pub name: Option<String>,
    /// `None` when `From:` did not clearly name one address.
    pub address: Option<String>,
    /// Display string, shown when there is no `address`.
    pub raw: String,
}

/// Download state of a message body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyState {
    None,
    Fetching,
    Ready,
    Failed,
}

impl BodyState {
    pub fn as_str(self) -> &'static str {
        match self {
            BodyState::None => "none",
            BodyState::Fetching => "fetching",
            BodyState::Ready => "ready",
            BodyState::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Result<BodyState> {
        Ok(match s {
            "none" => BodyState::None,
            "fetching" => BodyState::Fetching,
            "ready" => BodyState::Ready,
            "failed" => BodyState::Failed,
            other => return Err(CoreError::Parse(format!("unknown body_state {other}"))),
        })
    }
}

/// One message of a thread, as the reader shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageSummary {
    pub gm_msgid: u64,
    pub from: Sender,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// Unix seconds.
    pub date: i64,
    pub flags: Flags,
    pub labels: Vec<String>,
    pub snippet: Option<String>,
    pub has_attachments: bool,
    pub body_state: BodyState,
}

/// Sync cursor of one IMAP folder.
/// How much the database holds; see [`Store::kept`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    pub messages: u64,
    pub summaries: u64,
    /// Mails with a translation, in whatever language.
    pub translations: u64,
    /// Cached remote images.
    pub image_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderState {
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub highestmodseq: u64,
    /// Lowest UID whose headers are synced; `None` before the first window.
    pub synced_min_uid: Option<u32>,
    /// Unix seconds of the last deep reconcile.
    pub last_full_reconcile_at: Option<i64>,
}

pub struct Store {
    conn: Connection,
    /// Recent actions, so an Undo still knows what a finished op did.
    undo_log: Vec<ops::UndoEntry>,
}

impl Store {
    /// Opens (or creates) the database, enables WAL and runs pending
    /// migrations. A copy is written to `<path>.bak` before migrating.
    pub fn open(path: &Path) -> Result<Store> {
        let mut conn = Connection::open(path)?;
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(CoreError::Parse(format!(
                "journal_mode is {mode}, want wal"
            )));
        }
        conn.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;",
        )?;
        migrations::migrate(&mut conn, path)?;
        Ok(Store {
            conn,
            undo_log: Vec::new(),
        })
    }

    /// Opens an existing, migrated database for reading only.
    pub fn open_readonly(path: &Path) -> Result<Store> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != migrations::LATEST {
            return Err(CoreError::Parse(format!(
                "schema version {version}, want {}",
                migrations::LATEST
            )));
        }
        Ok(Store {
            conn,
            undo_log: Vec::new(),
        })
    }

    pub fn ensure_account(&mut self, email: &str) -> Result<AccountId> {
        self.conn.execute(
            "INSERT INTO accounts (email) VALUES (?1) ON CONFLICT (email) DO NOTHING",
            [email],
        )?;
        Ok(self
            .conn
            .query_row("SELECT id FROM accounts WHERE email = ?1", [email], |r| {
                r.get(0)
            })?)
    }

    /// Corrects the spelling of an account's address.
    pub fn rename_account(&mut self, acct: AccountId, email: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE accounts SET email = ?2 WHERE id = ?1",
            params![acct, email],
        )?;
        Ok(())
    }

    /// The folder with the given special-use attribute (`\All`, `\Junk`,
    /// `\Trash`). Folders are keyed by special use, never by their
    /// (localised) name, so the attribute is also stored as the path.
    pub fn ensure_special_folder(
        &mut self,
        acct: AccountId,
        special_use: &str,
    ) -> Result<FolderId> {
        self.conn.execute(
            "INSERT INTO folders (account_id, path, special_use) VALUES (?1, ?2, ?2)
             ON CONFLICT (account_id, path) DO NOTHING",
            params![acct, special_use],
        )?;
        Ok(self.conn.query_row(
            "SELECT id FROM folders WHERE account_id = ?1 AND path = ?2",
            params![acct, special_use],
            |r| r.get(0),
        )?)
    }

    /// Inserts or updates messages in one transaction, together with their
    /// labels, their FTS header row and the summaries of affected threads.
    /// Returns the `gm_msgid`s that were not stored before. Messages with
    /// a pending op are skipped: the op decides where they live.
    pub fn upsert_messages(
        &mut self,
        acct: AccountId,
        folder: FolderId,
        metas: &[MessageMeta],
    ) -> Result<Vec<u64>> {
        let tx = write_tx(&mut self.conn)?;
        let pending = ops::pending_in(&tx, acct)?;
        let mut touched = BTreeSet::new();
        let mut new = Vec::new();
        for m in metas {
            if pending.contains(&m.gm_msgid) {
                continue;
            }
            let (id, old_thrid) = upsert_one(&tx, acct, folder, m)?;
            touched.insert(m.gm_thrid as i64);
            match old_thrid {
                Some(t) => {
                    touched.insert(t);
                }
                None => new.push(m.gm_msgid),
            }
            set_labels(&tx, acct, id, &m.labels)?;
        }
        for thrid in touched {
            threads::refresh(&tx, acct, thrid)?;
        }
        tx.commit()?;
        Ok(new)
    }

    /// Applies flag and label changes to messages of `folder`. Returns the
    /// `gm_msgid`s whose flags or labels differed; unknown UIDs and messages
    /// with a pending op are skipped.
    pub fn apply_flag_updates(
        &mut self,
        acct: AccountId,
        folder: FolderId,
        updates: &[FlagUpdate],
    ) -> Result<Vec<u64>> {
        let tx = write_tx(&mut self.conn)?;
        let pending = ops::pending_in(&tx, acct)?;
        let mut touched = BTreeSet::new();
        let mut changed = Vec::new();
        for u in updates {
            let row: Option<(i64, i64, i64, u32)> = tx
                .query_row(
                    "SELECT id, gm_msgid, gm_thrid, flags FROM messages WHERE folder_id = ?1 AND uid = ?2",
                    params![folder, u.uid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((id, msgid, thrid, flags)) = row else {
                continue;
            };
            if pending.contains(&(msgid as u64)) {
                continue;
            }
            let mut old_labels = labels_of(&tx, id)?;
            let mut new_labels = u.labels.clone();
            old_labels.sort();
            new_labels.sort();
            new_labels.dedup();
            tx.execute(
                "UPDATE messages SET flags = ?2, modseq = ?3 WHERE id = ?1",
                params![id, u.flags.bits(), u.modseq as i64],
            )?;
            if flags != u.flags.bits() || old_labels != new_labels {
                set_labels(&tx, acct, id, &new_labels)?;
                changed.push(msgid as u64);
                touched.insert(thrid);
            }
        }
        for thrid in touched {
            threads::refresh(&tx, acct, thrid)?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// UIDs stored for `folder`, ascending.
    pub fn folder_uids(&self, folder: FolderId) -> Result<Vec<u32>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT uid FROM messages WHERE folder_id = ?1 ORDER BY uid")?;
        let rows = stmt.query_map([folder], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn folder_count(&self, folder: FolderId) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM messages WHERE folder_id = ?1",
            [folder],
            |r| r.get(0),
        )?)
    }

    /// Deletes the messages at `uids` in `folder` (expunged on the server).
    /// Returns their `(gm_msgid, gm_thrid)`. Messages with a pending op stay.
    pub fn remove_uids(
        &mut self,
        acct: AccountId,
        folder: FolderId,
        uids: &[u32],
    ) -> Result<Vec<(u64, u64)>> {
        let tx = write_tx(&mut self.conn)?;
        let pending = ops::pending_in(&tx, acct)?;
        let mut touched = BTreeSet::new();
        let mut removed = Vec::new();
        for uid in uids {
            let rows: Vec<(i64, i64, i64)> = {
                let mut stmt = tx.prepare_cached(
                    "SELECT id, gm_msgid, gm_thrid FROM messages WHERE folder_id = ?1 AND uid = ?2",
                )?;
                let it = stmt.query_map(params![folder, uid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                it.collect::<std::result::Result<_, _>>()?
            };
            for (id, msgid, thrid) in rows {
                if pending.contains(&(msgid as u64)) {
                    continue;
                }
                delete_message_row(&tx, id)?;
                removed.push((msgid as u64, thrid as u64));
                touched.insert(thrid);
            }
        }
        for thrid in touched {
            threads::refresh(&tx, acct, thrid)?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Marks every UID of `folder` as unknown (UIDVALIDITY changed). A
    /// re-fetch sets them again by `gm_msgid`; see [`Store::remove_unmapped`].
    pub fn reset_uids(&mut self, folder: FolderId) -> Result<()> {
        self.conn
            .execute("UPDATE messages SET uid = 0 WHERE folder_id = ?1", [folder])?;
        Ok(())
    }

    /// Rows at UID 0 with no pending op, in folders whose initial sync is
    /// done, as `(gm_msgid, folder)`: a UIDVALIDITY reset or a revert left
    /// them without a UID. Rows of a folder still being re-fetched wait
    /// for that re-fetch.
    pub fn unmapped_rows(&self, acct: AccountId) -> Result<Vec<(u64, FolderId)>> {
        let pending = ops::pending_in(&self.conn, acct)?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.gm_msgid, m.folder_id FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE m.account_id = ?1 AND m.uid = 0 AND f.synced_min_uid = 1
             ORDER BY m.id",
        )?;
        let rows = stmt
            .query_map([acct], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?
            .collect::<std::result::Result<Vec<(u64, FolderId)>, _>>()?;
        Ok(rows
            .into_iter()
            .filter(|(msgid, _)| !pending.contains(msgid))
            .collect())
    }

    /// Deletes the rows of `gm_msgids` that are still at UID 0 and have no
    /// pending op (Gmail has them nowhere). Returns `(gm_msgid, gm_thrid)`.
    pub fn remove_unmapped_msgids(
        &mut self,
        acct: AccountId,
        gm_msgids: &[u64],
    ) -> Result<Vec<(u64, u64)>> {
        let tx = write_tx(&mut self.conn)?;
        let pending = ops::pending_in(&tx, acct)?;
        let mut touched = BTreeSet::new();
        let mut removed = Vec::new();
        for msgid in gm_msgids {
            if pending.contains(msgid) {
                continue;
            }
            let row: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT id, gm_thrid FROM messages
                     WHERE account_id = ?1 AND gm_msgid = ?2 AND uid = 0",
                    params![acct, *msgid as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, thrid)) = row {
                delete_message_row(&tx, id)?;
                removed.push((*msgid, thrid as u64));
                touched.insert(thrid);
            }
        }
        for thrid in touched {
            threads::refresh(&tx, acct, thrid)?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Deletes rows of `folder` that a full re-fetch did not map again.
    pub fn remove_unmapped(
        &mut self,
        acct: AccountId,
        folder: FolderId,
    ) -> Result<Vec<(u64, u64)>> {
        self.remove_uids(acct, folder, &[0])
    }

    /// Records a downloaded body: the raw blob, the attachment index, the
    /// snippet and the FTS body text. An unreadable message is marked
    /// `failed` but keeps its raw blob.
    pub fn store_body(
        &mut self,
        acct: AccountId,
        gm_msgid: u64,
        raw: &BlobHash,
        raw_size: u64,
        parsed: &ParsedMessage,
    ) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        let (id, old_blob): (i64, Option<String>) = tx
            .query_row(
                "SELECT id, raw_blob FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
                params![acct, gm_msgid as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(CoreError::NotFound)?;
        if old_blob.as_deref() != Some(raw.0.as_str()) {
            tx.execute(
                "INSERT INTO blobs (hash, size, refcount) VALUES (?1, ?2, 1)
                 ON CONFLICT (hash) DO UPDATE SET refcount = refcount + 1",
                params![raw.0, raw_size as i64],
            )?;
            if let Some(old) = old_blob {
                tx.execute(
                    "UPDATE blobs SET refcount = refcount - 1 WHERE hash = ?1",
                    [old],
                )?;
            }
        }
        tx.execute("DELETE FROM parts WHERE message_id = ?1", [id])?;
        for p in &parsed.parts {
            tx.execute(
                "INSERT INTO parts (message_id, idx, mime, filename, size, content_id, disposition)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    p.idx,
                    p.mime,
                    p.filename,
                    p.size as i64,
                    p.content_id,
                    p.disposition.as_str()
                ],
            )?;
        }
        let state = if parsed.is_unreadable() {
            BodyState::Failed
        } else {
            BodyState::Ready
        };
        let has_attachments = parsed
            .parts
            .iter()
            .any(|p| p.disposition == Disposition::Attachment);
        let text = parsed.text.as_deref().map(crate::mime::readable_text);
        tx.execute(
            "UPDATE messages SET raw_blob = ?2, body_state = ?3, snippet = ?4, has_attachments = ?5
             WHERE id = ?1",
            params![
                id,
                raw.0,
                state.as_str(),
                text.as_deref().map(snippet),
                has_attachments
            ],
        )?;
        index_fts(&tx, id, text.as_deref())?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes the files of raw mails that no message has any more, because
    /// they were deleted forever or changed, and those that drafts attached.
    /// Returns how many. One that a draft or a waiting send still needs stays
    /// until a later call, and so does a [`DRAFT_FILE`] added a short time ago.
    pub fn remove_unused_blobs(&mut self, blobs: &BlobStore) -> Result<u32> {
        // Most calls end here, without the write lock.
        let due = |hash: &BlobHash, refcount: i64| {
            refcount != DRAFT_FILE || blobs.unused_for(hash) >= DRAFT_FILE_KEEP
        };
        let row = |r: &Row<'_>| Ok((BlobHash(r.get(0)?), r.get::<_, i64>(1)?));
        if !self
            .conn
            .prepare_cached("SELECT hash, refcount FROM blobs WHERE refcount <= 0")?
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .any(|(hash, refcount)| due(hash, *refcount))
        {
            return Ok(0);
        }
        // Held while the files go, so nothing starts to use one meanwhile.
        let tx = write_tx(&mut self.conn)?;
        let unused: Vec<(BlobHash, i64)> = tx
            .prepare(
                "SELECT hash, refcount FROM blobs WHERE refcount <= 0
                   AND hash NOT IN (SELECT raw_blob FROM messages WHERE raw_blob IS NOT NULL)
                   AND NOT EXISTS (SELECT 1 FROM outbox WHERE raw_blob = hash
                                     AND state IN ('scheduled', 'sending'))
                   AND NOT EXISTS (SELECT 1 FROM drafts WHERE instr(attachments_json, hash))",
            )?
            .query_map([], row)?
            .collect::<rusqlite::Result<_>>()?;
        let mut removed = 0;
        for (hash, refcount) in unused {
            if !due(&hash, refcount) {
                continue;
            }
            if let Err(e) = blobs.remove(&hash) {
                tracing::warn!(class = e.class(), "a mail file was not deleted");
                continue;
            }
            tx.execute("DELETE FROM blobs WHERE hash = ?1", [&hash.0])?;
            removed += 1;
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn raw_blob(&self, acct: AccountId, gm_msgid: u64) -> Result<Option<BlobHash>> {
        let h: Option<String> = self
            .conn
            .query_row(
                "SELECT raw_blob FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
                params![acct, gm_msgid as i64],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(CoreError::NotFound)?;
        Ok(h.map(BlobHash))
    }

    /// Rows with a raw blob whose sender was never read from the headers,
    /// as `(id, gm_msgid, raw_blob)`, for ids above `after_id`.
    pub fn unchecked_sender_blobs(
        &self,
        acct: AccountId,
        after_id: i64,
        limit: u32,
    ) -> Result<Vec<(i64, u64, BlobHash)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, gm_msgid, raw_blob FROM messages
             WHERE account_id = ?1 AND id > ?2 AND raw_blob IS NOT NULL
               AND sender_checked = 0 AND from_email IS NULL
             ORDER BY id LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![acct, after_id, limit], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, BlobHash(r.get(2)?)))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Messages with a raw blob, as `(id, raw_blob)`, for ids above
    /// `after_id`.
    pub(crate) fn body_blobs(&self, after_id: i64, limit: u32) -> Result<Vec<(i64, BlobHash)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, raw_blob FROM messages
             WHERE id > ?1 AND raw_blob IS NOT NULL ORDER BY id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![after_id, limit], |r| {
            Ok((r.get(0)?, BlobHash(r.get(1)?)))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Makes the snippet and the search entry again from readable body text
    /// given as `(id, raw_blob, text)`, unless a message got another body
    /// meanwhile. Returns the `gm_thrid`s whose snippet changed.
    pub(crate) fn replace_body_text(
        &mut self,
        rows: &[(i64, BlobHash, String)],
    ) -> Result<Vec<u64>> {
        let tx = write_tx(&mut self.conn)?;
        let mut touched = BTreeSet::new();
        for (id, raw, text) in rows {
            let row: Option<(i64, Option<String>)> = tx
                .prepare_cached(
                    "SELECT gm_thrid, snippet FROM messages WHERE id = ?1 AND raw_blob = ?2",
                )?
                .query_row(params![id, raw.0], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((thrid, old)) = row else {
                continue;
            };
            let new = snippet(text);
            if old.as_deref() != Some(new.as_str()) {
                tx.prepare_cached("UPDATE messages SET snippet = ?2 WHERE id = ?1")?
                    .execute(params![id, new])?;
                touched.insert(thrid as u64);
            }
            index_fts(&tx, *id, Some(text))?;
        }
        tx.commit()?;
        Ok(touched.into_iter().collect())
    }

    /// The highest UIDs of `folder` under `below` whose sender was never
    /// read from the headers, as a range at most `window` wide.
    pub fn unchecked_sender_uids(
        &self,
        folder: FolderId,
        below: u32,
        window: u32,
    ) -> Result<Option<RangeInclusive<u32>>> {
        const UNCHECKED: &str = "FROM messages
             WHERE folder_id = ?1 AND sender_checked = 0 AND from_email IS NULL";
        let hi: Option<u32> = self
            .conn
            .prepare_cached(&format!(
                "SELECT max(uid) {UNCHECKED} AND uid > 0 AND uid < ?2"
            ))?
            .query_row(params![folder, below], |r| r.get(0))?;
        let Some(hi) = hi else {
            return Ok(None);
        };
        let lo: u32 = self
            .conn
            .prepare_cached(&format!(
                "SELECT min(uid) {UNCHECKED} AND uid BETWEEN ?2 AND ?3"
            ))?
            .query_row(
                params![folder, hi.saturating_sub(window - 1).max(1), hi],
                |r| r.get(0),
            )?;
        Ok(Some(lo..=hi))
    }

    /// Stores senders read from the headers of messages that have none yet.
    /// Rows that have an address, and unknown messages, are left alone.
    /// Returns the `gm_thrid`s of the rows changed.
    pub fn fill_senders(&mut self, acct: AccountId, senders: &[(u64, Sender)]) -> Result<Vec<u64>> {
        let tx = write_tx(&mut self.conn)?;
        let mut touched = BTreeSet::new();
        for (msgid, sender) in senders {
            let row: Option<(i64, i64)> = tx
                .prepare_cached(
                    "SELECT id, gm_thrid FROM messages
                     WHERE account_id = ?1 AND gm_msgid = ?2 AND from_email IS NULL",
                )?
                .query_row(params![acct, *msgid as i64], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if let Some((id, thrid)) = row
                && set_sender(&tx, id, sender)?
            {
                touched.insert(thrid);
            }
        }
        for thrid in &touched {
            threads::refresh(&tx, acct, *thrid)?;
        }
        tx.commit()?;
        Ok(touched.into_iter().map(|t| t as u64).collect())
    }

    /// The attachment index of a message.
    pub fn parts(&self, acct: AccountId, gm_msgid: u64) -> Result<Vec<PartInfo>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.idx, p.mime, p.filename, p.size, p.content_id, p.disposition
             FROM parts p JOIN messages m ON m.id = p.message_id
             WHERE m.account_id = ?1 AND m.gm_msgid = ?2 ORDER BY p.idx",
        )?;
        let rows = stmt.query_map(params![acct, gm_msgid as i64], |r| {
            Ok(PartInfo {
                idx: r.get(0)?,
                mime: r.get(1)?,
                filename: r.get(2)?,
                size: r.get::<_, i64>(3)? as u64,
                content_id: r.get(4)?,
                disposition: if r.get::<_, String>(5)? == "inline" {
                    Disposition::Inline
                } else {
                    Disposition::Attachment
                },
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Messages of `folder` without a body, newest first:
    /// `(gm_msgid, uid, size)`.
    pub fn bodies_to_fetch(&self, folder: FolderId, limit: u32) -> Result<Vec<(u64, u32, u32)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT gm_msgid, uid, size FROM messages
             WHERE folder_id = ?1 AND body_state IN ('none', 'fetching') AND uid > 0
             ORDER BY internal_date DESC, id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![folder, limit], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn kv_get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn kv_set(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Thread ids of the given messages, deduplicated.
    pub fn thread_ids(&self, acct: AccountId, gm_msgids: &[u64]) -> Result<Vec<u64>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT gm_thrid FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
        )?;
        let mut out = BTreeSet::new();
        for id in gm_msgids {
            if let Some(t) = stmt
                .query_row(params![acct, *id as i64], |r| r.get::<_, i64>(0))
                .optional()?
            {
                out.insert(t as u64);
            }
        }
        Ok(out.into_iter().collect())
    }

    /// The subset of `gm_msgids` that carry `label`.
    pub fn with_label(&self, acct: AccountId, gm_msgids: &[u64], label: &str) -> Result<Vec<u64>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT 1 FROM messages m JOIN message_labels ml ON ml.message_id = m.id
             JOIN labels l ON l.id = ml.label_id
             WHERE m.account_id = ?1 AND m.gm_msgid = ?2 AND l.name = ?3",
        )?;
        let mut out = Vec::new();
        for id in gm_msgids {
            if stmt.exists(params![acct, *id as i64, label])? {
                out.push(*id);
            }
        }
        Ok(out)
    }

    /// Messages whose body is not downloaded yet.
    pub fn pending_bodies(&self, acct: AccountId) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM messages WHERE account_id = ?1 AND body_state IN ('none', 'fetching')",
            [acct],
            |r| r.get(0),
        )?)
    }

    /// Whether the initial header sync finished for every synced folder.
    pub fn initial_sync_done(&self, acct: AccountId, special_uses: &[&str]) -> Result<bool> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT synced_min_uid FROM folders WHERE account_id = ?1 AND special_use = ?2",
        )?;
        for su in special_uses {
            let min: Option<Option<u32>> =
                stmt.query_row(params![acct, su], |r| r.get(0)).optional()?;
            if min.flatten() != Some(1) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The messages of a thread, oldest first.
    pub fn thread_messages(&self, acct: AccountId, thrid: u64) -> Result<Vec<MessageSummary>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, gm_msgid, from_addr, to_json, cc_json, subject, internal_date, flags,
                    snippet, has_attachments, body_state, from_name, from_email
             FROM messages WHERE account_id = ?1 AND gm_thrid = ?2 ORDER BY internal_date, id",
        )?;
        let rows = stmt.query_map(params![acct, thrid as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                MessageSummary {
                    gm_msgid: r.get::<_, i64>(1)? as u64,
                    from: Sender {
                        name: r.get(11)?,
                        address: r.get(12)?,
                        raw: r.get(2)?,
                    },
                    to: parse_list(&r.get::<_, String>(3)?),
                    cc: parse_list(&r.get::<_, String>(4)?),
                    subject: r.get(5)?,
                    date: r.get(6)?,
                    flags: Flags::from_bits_truncate(r.get(7)?),
                    labels: Vec::new(),
                    snippet: r.get(8)?,
                    has_attachments: r.get(9)?,
                    body_state: BodyState::parse(&r.get::<_, String>(10)?)
                        .unwrap_or(BodyState::None),
                },
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, mut m) = row?;
            m.labels = labels_of(&self.conn, id)?;
            m.labels.sort();
            out.push(m);
        }
        Ok(out)
    }

    /// The special-use attribute (`\All`, ...) of a folder.
    pub fn folder_special_use(&self, folder: FolderId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT special_use FROM folders WHERE id = ?1",
                [folder],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn msgid_for_uid(&self, folder: FolderId, uid: u32) -> Result<Option<u64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT gm_msgid FROM messages WHERE folder_id = ?1 AND uid = ?2",
                params![folder, uid],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(|v| v as u64))
    }

    /// The folder with this special use, if it was ever synced.
    pub fn folder_id(&self, acct: AccountId, special_use: &str) -> Result<Option<FolderId>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE account_id = ?1 AND special_use = ?2",
                params![acct, special_use],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The account of this database, if any: each holds one.
    pub fn first_account(&self) -> Result<Option<(AccountId, String)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, email FROM accounts ORDER BY id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Where a message currently lives on the server.
    pub fn message_location(
        &self,
        acct: AccountId,
        gm_msgid: u64,
    ) -> Result<Option<(FolderId, u32)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT folder_id, uid FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
                params![acct, gm_msgid as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn body_state(&self, acct: AccountId, gm_msgid: u64) -> Result<BodyState> {
        let s: String = self
            .conn
            .query_row(
                "SELECT body_state FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
                params![acct, gm_msgid as i64],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(CoreError::NotFound)?;
        BodyState::parse(&s)
    }

    pub fn set_body_state(
        &mut self,
        acct: AccountId,
        gm_msgid: u64,
        state: BodyState,
    ) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE messages SET body_state = ?3 WHERE account_id = ?1 AND gm_msgid = ?2",
            params![acct, gm_msgid as i64, state.as_str()],
        )?;
        if n == 0 {
            return Err(CoreError::NotFound);
        }
        Ok(())
    }

    /// Sets the Gmail category of a message. Unknown messages are ignored.
    pub fn set_category(&mut self, acct: AccountId, gm_msgid: u64, category: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET category = ?3 WHERE account_id = ?1 AND gm_msgid = ?2",
            params![acct, gm_msgid as i64, category],
        )?;
        Ok(())
    }

    /// Marks the messages at `uids` in `folder` as having attachments,
    /// as far as their body is not downloaded: a parsed body knows better.
    pub fn mark_attachments_for_uids(&mut self, folder: FolderId, uids: &[u32]) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE messages SET has_attachments = 1
                 WHERE folder_id = ?1 AND uid = ?2 AND body_state <> 'ready'",
            )?;
            for uid in uids {
                stmt.execute(params![folder, uid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Sets the category of the messages at `uids` in `folder`.
    pub fn set_category_for_uids(
        &mut self,
        folder: FolderId,
        uids: &[u32],
        category: &str,
    ) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        {
            let mut stmt = tx.prepare_cached(
                "UPDATE messages SET category = ?3 WHERE folder_id = ?1 AND uid = ?2",
            )?;
            for uid in uids {
                stmt.execute(params![folder, uid, category])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// `(uid, gm_msgid)` of Inbox messages in `folder` without a category,
    /// at `from_uid` or above, or received at `since` (Unix time) or later.
    pub fn uncategorised_inbox(
        &self,
        folder: FolderId,
        from_uid: u32,
        since: i64,
    ) -> Result<Vec<(u32, u64)>> {
        // From the label: the Inbox is small, All Mail is not. SQLite keeps
        // the order of a CROSS JOIN; left alone it walks the folder.
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.uid, m.gm_msgid FROM labels l
             CROSS JOIN message_labels ml ON ml.label_id = l.id
             CROSS JOIN messages m ON m.id = ml.message_id
             WHERE l.name = '\\Inbox' AND m.folder_id = ?1 AND m.uid <> 0
               AND m.category IS NULL AND (m.uid >= ?2 OR m.internal_date >= ?3)
             ORDER BY m.uid",
        )?;
        let rows = stmt.query_map(params![folder, from_uid, since], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Indexes the plain-text body of a message for search.
    pub fn set_body_text(&mut self, acct: AccountId, gm_msgid: u64, text: &str) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        let id: i64 = tx
            .query_row(
                "SELECT id FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
                params![acct, gm_msgid as i64],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(CoreError::NotFound)?;
        index_fts(&tx, id, Some(text))?;
        tx.commit()?;
        Ok(())
    }

    pub fn folder_state(&self, folder: FolderId) -> Result<FolderState> {
        self.conn
            .query_row(
                "SELECT uidvalidity, uidnext, highestmodseq, synced_min_uid, last_full_reconcile_at
                 FROM folders WHERE id = ?1",
                [folder],
                |r| {
                    Ok(FolderState {
                        uidvalidity: r.get(0)?,
                        uidnext: r.get(1)?,
                        highestmodseq: r.get::<_, i64>(2)? as u64,
                        synced_min_uid: r.get(3)?,
                        last_full_reconcile_at: r.get(4)?,
                    })
                },
            )
            .optional()?
            .ok_or(CoreError::NotFound)
    }

    pub fn save_folder_state(&mut self, folder: FolderId, s: &FolderState) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE folders SET uidvalidity = ?2, uidnext = ?3, highestmodseq = ?4,
                synced_min_uid = ?5, last_full_reconcile_at = ?6 WHERE id = ?1",
            params![
                folder,
                s.uidvalidity,
                s.uidnext,
                s.highestmodseq as i64,
                s.synced_min_uid,
                s.last_full_reconcile_at
            ],
        )?;
        if n == 0 {
            return Err(CoreError::NotFound);
        }
        Ok(())
    }

    pub fn list_threads(
        &self,
        acct: AccountId,
        view: View,
        after: Option<ThreadCursor>,
        limit: u32,
    ) -> Result<Vec<ThreadSummary>> {
        threads::list(&self.conn, acct, &view, None, after, limit)
    }

    /// Like [`Store::list_threads`], but only the conversations with unread
    /// mail, and those of `keep` (read meanwhile) that are still in `view`.
    pub fn list_unread_threads(
        &self,
        acct: AccountId,
        view: View,
        keep: &[u64],
        after: Option<ThreadCursor>,
        limit: u32,
    ) -> Result<Vec<ThreadSummary>> {
        threads::list(&self.conn, acct, &view, Some(keep), after, limit)
    }

    /// Unread conversations in `view`, for the sidebar and tab counts.
    pub fn unread_threads(&self, acct: AccountId, view: View) -> Result<u32> {
        threads::unread(&self.conn, acct, &view)
    }

    /// Those of `gm_msgids` that are in the Inbox, oldest first.
    pub fn inbox_messages(&self, acct: AccountId, gm_msgids: &[u64]) -> Result<Vec<InboxMessage>> {
        threads::inbox_messages(&self.conn, acct, gm_msgids)
    }

    /// Those of `thrids` that have an unread message in `view`.
    pub fn unread_of(&self, acct: AccountId, view: View, thrids: &[u64]) -> Result<Vec<u64>> {
        threads::unread_of(&self.conn, acct, &view, thrids)
    }

    /// Full-text search over subject, addresses and body. Returns
    /// `gm_msgid`s, best match first.
    pub fn search(&self, acct: AccountId, q: &str, limit: u32) -> Result<Vec<u64>> {
        let Some(fts) = parse_query(q).fts() else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.gm_msgid FROM messages_fts f JOIN messages m ON m.id = f.rowid
             WHERE messages_fts MATCH ?1 AND m.account_id = ?2
             ORDER BY f.rank LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![fts, acct, limit], |r| r.get::<_, i64>(0))?;
        Ok(rows
            .map(|r| r.map(|v| v as u64))
            .collect::<std::result::Result<_, _>>()?)
    }

    /// Local search, one hit per thread, best thread first. Empty for a
    /// query only Gmail understands.
    pub fn search_local(&self, acct: AccountId, q: &Query, limit: u32) -> Result<Vec<SearchHit>> {
        if q.server_only || q.is_empty() {
            return Ok(Vec::new());
        }
        let att = if q.has_attachment {
            "AND m.has_attachments = 1"
        } else {
            ""
        };
        let unread = if q.unread {
            "AND (m.flags & 1) = 0"
        } else {
            ""
        };
        let starred = if q.starred {
            "AND (m.flags & 2) <> 0"
        } else {
            ""
        };
        // Inside the search for the best message of a thread: one in Trash
        // must not hide another that matches.
        let place = match q.place {
            Place::Mail => {
                r"AND m.folder_id NOT IN
                    (SELECT id FROM folders WHERE special_use IN ('\Junk', '\Trash'))"
            }
            Place::Spam => {
                r"AND m.folder_id IN (SELECT id FROM folders WHERE special_use = '\Junk')"
            }
            Place::Trash => {
                r"AND m.folder_id IN (SELECT id FROM folders WHERE special_use = '\Trash')"
            }
            Place::Anywhere => "",
        };
        let (sql, args): (String, Vec<Value>) = match q.fts() {
            Some(fts) => (
                format!(
                    "SELECT {HIT_COLS} FROM (
                       SELECT m.*, f.rank AS rk,
                              row_number() OVER (PARTITION BY m.gm_thrid ORDER BY f.rank) AS rn
                       FROM messages_fts f JOIN messages m ON m.id = f.rowid
                       WHERE messages_fts MATCH ?1 AND m.account_id = ?2
                         {att} {unread} {starred} {place}) m
                     WHERE rn = 1 ORDER BY rk LIMIT ?3"
                ),
                vec![
                    Value::Text(fts),
                    Value::Integer(acct),
                    Value::Integer(limit.into()),
                ],
            ),
            None => (
                format!(
                    "SELECT {HIT_COLS} FROM (
                       SELECT m.*, row_number() OVER (PARTITION BY m.gm_thrid
                                                      ORDER BY m.internal_date DESC) AS rn
                       FROM messages m WHERE m.account_id = ?1
                         {att} {unread} {starred} {place}) m
                     WHERE rn = 1 ORDER BY m.internal_date DESC LIMIT ?2"
                ),
                vec![Value::Integer(acct), Value::Integer(limit.into())],
            ),
        };
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| hit_row(r, q))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn remote_cached(&self, url: &str) -> Result<Option<(String, BlobHash)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT mime, blob FROM remote_cache WHERE url = ?1",
                [url],
                |r| Ok((r.get(0)?, BlobHash(r.get(1)?))),
            )
            .optional()?)
    }

    /// `size` is the image's length in bytes, counted by
    /// [`Store::remote_cache_trim`].
    pub fn remote_cache_put(
        &mut self,
        url: &str,
        mime: &str,
        h: &BlobHash,
        size: u64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO remote_cache (url, mime, blob, fetched_at, size)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![url, mime, h.0, crate::sync::unix_now(), size as i64],
        )?;
        Ok(())
    }

    /// Drops the oldest cached remote images until the rest add up to at
    /// most `max_bytes`. Returns the blobs that no cached image uses any
    /// more, for the caller to delete from the store of remote images.
    pub fn remote_cache_trim(&mut self, max_bytes: u64) -> Result<Vec<BlobHash>> {
        let max = i64::try_from(max_bytes).unwrap_or(i64::MAX);
        let tx = write_tx(&mut self.conn)?;
        let mut total: i64 =
            tx.query_row("SELECT COALESCE(SUM(size), 0) FROM remote_cache", [], |r| {
                r.get(0)
            })?;
        let mut unused = Vec::new();
        if total > max {
            let oldest_first: Vec<(String, String, i64)> = {
                let mut stmt = tx.prepare(
                    "SELECT url, blob, size FROM remote_cache ORDER BY fetched_at, rowid",
                )?;
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<std::result::Result<_, _>>()?
            };
            for (url, blob, size) in oldest_first {
                if total <= max {
                    break;
                }
                tx.execute("DELETE FROM remote_cache WHERE url = ?1", [&url])?;
                total -= size;
                let used: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM remote_cache WHERE blob = ?1)",
                    [&blob],
                    |r| r.get(0),
                )?;
                if !used {
                    unused.push(BlobHash(blob));
                }
            }
        }
        tx.commit()?;
        Ok(unused)
    }

    /// Empties the image cache. Returns its blobs. Not a trim to 0: rows of
    /// older builds have no size.
    pub fn remote_cache_clear(&mut self) -> Result<Vec<BlobHash>> {
        let mut rows = self
            .conn
            .prepare("DELETE FROM remote_cache RETURNING blob")?;
        let blobs = rows.query_map([], |r| r.get(0).map(BlobHash))?;
        Ok(blobs.collect::<rusqlite::Result<_>>()?)
    }

    /// "Always show images" for an address or a whole domain.
    pub fn allow_sender(&mut self, acct: AccountId, sender_or_domain: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO remote_content_allow (account_id, sender_or_domain)
             VALUES (?1, ?2)",
            params![acct, sender_or_domain.trim().to_lowercase()],
        )?;
        Ok(())
    }

    /// What [`Self::allow_sender`] keeps, in order.
    pub fn allowed_senders(&self, acct: AccountId) -> Result<Vec<String>> {
        let mut rows = self.conn.prepare(
            "SELECT sender_or_domain FROM remote_content_allow
             WHERE account_id = ?1 ORDER BY sender_or_domain",
        )?;
        let senders = rows.query_map([acct], |r| r.get(0))?;
        Ok(senders.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes back [`Self::allow_sender`].
    pub fn forget_sender(&mut self, acct: AccountId, sender_or_domain: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM remote_content_allow WHERE account_id = ?1 AND sender_or_domain = ?2",
            params![acct, sender_or_domain],
        )?;
        Ok(())
    }

    /// Counts what the database holds, for all accounts.
    pub fn kept(&self) -> Result<Kept> {
        Ok(self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM messages),
                    (SELECT COUNT(*) FROM summaries),
                    (SELECT COUNT(DISTINCT message_id) FROM translations),
                    (SELECT COALESCE(SUM(size), 0) FROM remote_cache)",
            [],
            |r| {
                let n = |i| r.get::<_, i64>(i).map(|n| n as u64);
                Ok(Kept {
                    messages: n(0)?,
                    summaries: n(1)?,
                    translations: n(2)?,
                    image_bytes: n(3)?,
                })
            },
        )?)
    }

    /// Whether `addr` or its domain is allowed. `addr` is the bare address
    /// of a parsed `From:` mailbox, never the stored `Name <addr>` display
    /// string: a quoted local part or a display name can hold `<`, `>` and
    /// an allowed address. A value with no `@` is not an address.
    pub fn sender_allowed(&self, acct: AccountId, addr: &str) -> Result<bool> {
        let addr = addr.trim().to_lowercase();
        // A real address has one `@` and no angle brackets. Anything else is a
        // header the parser read loosely, which could end in an allowed domain.
        if addr.contains(['<', '>']) || addr.matches('@').count() != 1 {
            return Ok(false);
        }
        let Some(domain) = addr.rsplit_once('@').map(|(_, d)| d.to_owned()) else {
            return Ok(false);
        };
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM remote_content_allow
                            WHERE account_id = ?1 AND sender_or_domain IN (?2, ?3))",
            params![acct, addr, domain],
            |r| r.get(0),
        )?)
    }

    /// The hit for one message, highlighted for `q`.
    pub fn search_hit(
        &self,
        acct: AccountId,
        gm_msgid: u64,
        q: &Query,
    ) -> Result<Option<SearchHit>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {HIT_COLS} FROM messages m WHERE m.account_id = ?1 AND m.gm_msgid = ?2"
                ),
                params![acct, gm_msgid as i64],
                |r| hit_row(r, q),
            )
            .optional()?)
    }
}

const HIT_COLS: &str = "m.gm_thrid, m.gm_msgid, m.from_addr, m.internal_date, m.subject, m.snippet, m.has_attachments, \
     m.from_name, m.from_email";

fn hit_row(r: &rusqlite::Row, q: &Query) -> rusqlite::Result<SearchHit> {
    let subject: String = r.get(4)?;
    let snippet: Option<String> = r.get(5)?;
    Ok(SearchHit {
        thrid: r.get::<_, i64>(0)? as u64,
        gm_msgid: r.get::<_, i64>(1)? as u64,
        from: Sender {
            name: r.get(7)?,
            address: r.get(8)?,
            raw: r.get(2)?,
        },
        date: r.get(3)?,
        subject: highlight(&subject, q),
        snippet: snippet.map(|s| highlight(&s, q)).unwrap_or_default(),
        has_attachments: r.get(6)?,
    })
}

#[cfg(any(test, feature = "testing"))]
impl Store {
    /// A write transaction opened the way the store opens them: it reads,
    /// runs `between` (where another connection may write), then writes
    /// and commits.
    pub fn write_after_read_for_test(&mut self, between: impl FnOnce()) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        tx.query_row("SELECT count(*) FROM ops", [], |r| r.get::<_, i64>(0))?;
        between();
        tx.execute(
            "INSERT INTO kv (key, value) VALUES ('race', 'first')
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// Starts a write transaction that takes the write lock at once
/// (`BEGIN IMMEDIATE`). A deferred one starts as a read and fails with
/// `SQLITE_BUSY_SNAPSHOT` (busy_timeout does not help) when it first
/// writes after another connection committed meanwhile; an immediate one
/// waits for the other writer instead.
pub(crate) fn write_tx(conn: &mut Connection) -> Result<Transaction<'_>> {
    Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

/// Sets the sender of a row without an address. Headers with no `From:`
/// for a row that has one are an incomplete answer and change nothing.
/// Returns whether the row changed what it shows. The search index keeps
/// the text of the first sync.
fn set_sender(tx: &Transaction, id: i64, s: &Sender) -> Result<bool> {
    let old: String = tx
        .prepare_cached("SELECT from_addr FROM messages WHERE id = ?1")?
        .query_row([id], |r| r.get(0))?;
    if s.raw.is_empty() && !old.is_empty() {
        return Ok(false);
    }
    tx.prepare_cached(
        "UPDATE messages SET from_addr = ?2, from_name = ?3, from_email = ?4, sender_checked = 1
         WHERE id = ?1",
    )?
    .execute(params![id, s.raw, s.name, s.address])?;
    Ok(s.address.is_some() || s.raw != old)
}

/// Returns the row id and, for an existing row, its previous thread id.
fn upsert_one(
    tx: &Transaction,
    acct: AccountId,
    folder: FolderId,
    m: &MessageMeta,
) -> Result<(i64, Option<i64>)> {
    let existing: Option<(i64, i64, bool)> = tx
        .query_row(
            "SELECT id, gm_thrid, from_email IS NULL FROM messages
             WHERE account_id = ?1 AND gm_msgid = ?2",
            params![acct, m.gm_msgid as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((id, old_thrid, no_sender)) = existing {
        // Headers are immutable for a given X-GM-MSGID; only the mutable
        // state and the location change.
        tx.execute(
            "UPDATE messages SET gm_thrid = ?2, folder_id = ?3, uid = ?4, flags = ?5,
                modseq = ?6, bodystructure = coalesce(?7, bodystructure)
             WHERE id = ?1",
            params![
                id,
                m.gm_thrid as i64,
                folder,
                m.uid,
                m.flags.bits(),
                m.modseq as i64,
                m.bodystructure
            ],
        )?;
        if no_sender {
            let sender = Sender {
                name: m.from_name.clone(),
                address: m.from_email.clone(),
                raw: m.from.clone(),
            };
            set_sender(tx, id, &sender)?;
        }
        return Ok((id, Some(old_thrid)));
    }
    tx.execute(
        "INSERT INTO messages (account_id, gm_msgid, gm_thrid, folder_id, uid, internal_date,
            size, flags, modseq, message_id_hdr, in_reply_to, references_hdr, subject,
            from_addr, to_json, cc_json, bodystructure, from_name, from_email,
            sender_checked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, 1)",
        params![
            acct,
            m.gm_msgid as i64,
            m.gm_thrid as i64,
            folder,
            m.uid,
            m.internal_date,
            m.size,
            m.flags.bits(),
            m.modseq as i64,
            m.message_id,
            m.in_reply_to,
            (!m.references.is_empty()).then(|| m.references.join(" ")),
            m.subject,
            m.from,
            json_list(&m.to),
            json_list(&m.cc),
            m.bodystructure,
            m.from_name,
            m.from_email,
        ],
    )?;
    let id = tx.last_insert_rowid();
    index_fts(tx, id, None)?;
    Ok((id, None))
}

/// Writes the FTS row of a message from its stored headers. `body` is `None`
/// when no body is known yet.
fn index_fts(tx: &Transaction, id: i64, body: Option<&str>) -> Result<()> {
    let (subject, from, to, cc): (String, String, String, String) = tx.query_row(
        "SELECT subject, from_addr, to_json, cc_json FROM messages WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let addrs = format!(
        "{} {}",
        parse_list(&to).join(" "),
        parse_list(&cc).join(" ")
    );
    tx.execute(
        "INSERT OR REPLACE INTO messages_fts (rowid, subject, from_addr, to_addrs, body_text)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            normalize(&subject),
            normalize(&from),
            normalize(&addrs),
            normalize(body.unwrap_or(""))
        ],
    )?;
    Ok(())
}

/// Deletes one message row with its FTS entry and releases its raw blob, and
/// the copy that was kept to send it. [`Store::remove_unused_blobs`] deletes
/// the files.
fn delete_message_row(tx: &Transaction, id: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO blobs (hash, size, refcount)
         SELECT DISTINCT o.raw_blob, 0, 0 FROM outbox o JOIN messages m
           ON m.account_id = o.account_id
          AND trim(m.message_id_hdr, '<>') = trim(o.message_id, '<>')
         WHERE m.id = ?1
         ON CONFLICT (hash) DO NOTHING",
        [id],
    )?;
    tx.execute(
        "UPDATE blobs SET refcount = refcount - 1
         WHERE hash = (SELECT raw_blob FROM messages WHERE id = ?1)",
        [id],
    )?;
    tx.execute("DELETE FROM messages_fts WHERE rowid = ?1", [id])?;
    tx.execute("DELETE FROM messages WHERE id = ?1", [id])?;
    Ok(())
}

fn set_labels(tx: &Transaction, acct: AccountId, message_id: i64, labels: &[String]) -> Result<()> {
    tx.execute(
        "DELETE FROM message_labels WHERE message_id = ?1",
        [message_id],
    )?;
    for name in labels {
        let system_kind = crate::gmail::labels::system_kind(name);
        tx.execute(
            "INSERT INTO labels (account_id, name, system_kind) VALUES (?1, ?2, ?3)
             ON CONFLICT (account_id, name) DO NOTHING",
            params![acct, name, system_kind],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO message_labels (message_id, label_id)
             SELECT ?1, id FROM labels WHERE account_id = ?2 AND name = ?3",
            params![message_id, acct, name],
        )?;
    }
    Ok(())
}

/// The first ~200 characters of the readable body, whitespace collapsed.
fn snippet(text: &str) -> String {
    // Mailers pad their preview line with words that show nothing.
    let invisible = |c| {
        matches!(
            c,
            '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'
        )
    };
    text.split_whitespace()
        .filter(|word| !word.chars().all(invisible))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

fn labels_of(tx: &Connection, message_id: i64) -> Result<Vec<String>> {
    let mut stmt = tx.prepare_cached(
        "SELECT l.name FROM message_labels ml JOIN labels l ON l.id = ml.label_id WHERE ml.message_id = ?1",
    )?;
    let rows = stmt.query_map([message_id], |r| r.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn json_list(items: &[String]) -> String {
    serde_json::to_string(items).expect("a list of strings always serialises")
}

fn parse_list(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}
