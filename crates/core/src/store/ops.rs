//! Persistent queue of user actions waiting for Gmail.
//!
//! An op is one action on one thread's messages in one folder scope. Rows
//! live in the `ops` table with state `queued`, `running` or `failed`; a
//! finished op is deleted. The queue is fed by the local apply step and
//! drained by the op runner.

use super::{Flags, Store, delete_message_row, labels_of, set_labels, threads, write_tx};
use crate::events::short_error;
use crate::{AccountId, CoreError, FolderId, Result};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

pub type OpId = i64;

/// Which folder an action works in: the view the user clicked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Mail,
    Trash,
    Spam,
}

impl Scope {
    /// Special-use attribute of the folder behind this scope.
    pub fn special_use(self) -> &'static str {
        match self {
            Scope::Mail => "\\All",
            Scope::Trash => "\\Trash",
            Scope::Spam => "\\Junk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Archive,
    Unarchive,
    Trash,
    Restore,
    Spam,
    NotSpam,
    DeleteForever,
    SetSeen(bool),
    SetStarred(bool),
}

impl OpKind {
    fn as_str(self) -> &'static str {
        match self {
            OpKind::Archive => "archive",
            OpKind::Unarchive => "unarchive",
            OpKind::Trash => "trash",
            OpKind::Restore => "restore",
            OpKind::Spam => "spam",
            OpKind::NotSpam => "not_spam",
            OpKind::DeleteForever => "delete_forever",
            OpKind::SetSeen(true) => "seen",
            OpKind::SetSeen(false) => "unseen",
            OpKind::SetStarred(true) => "star",
            OpKind::SetStarred(false) => "unstar",
        }
    }

    fn parse(s: &str) -> Result<OpKind> {
        Ok(match s {
            "archive" => OpKind::Archive,
            "unarchive" => OpKind::Unarchive,
            "trash" => OpKind::Trash,
            "restore" => OpKind::Restore,
            "spam" => OpKind::Spam,
            "not_spam" => OpKind::NotSpam,
            "delete_forever" => OpKind::DeleteForever,
            "seen" => OpKind::SetSeen(true),
            "unseen" => OpKind::SetSeen(false),
            "star" => OpKind::SetStarred(true),
            "unstar" => OpKind::SetStarred(false),
            other => return Err(CoreError::Parse(format!("unknown op kind {other:?}"))),
        })
    }
}

/// An action or a send that has not reached Gmail, for the Diagnostics
/// screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    /// As stored: `archive`, `trash`, … or `send`.
    pub kind: String,
    /// Failed for good; otherwise it waits or runs.
    pub failed: bool,
    /// Unix seconds.
    pub created_at: i64,
    /// Tries that failed.
    pub attempts: u32,
    /// The text of the last error, cut if it is long. It can hold an address: not for a log.
    pub error: Option<String>,
}

/// State of one message before the action: what the op acts on, and what
/// an undo restores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prior {
    pub gm_msgid: u64,
    pub folder: FolderId,
    /// 0 = UID not known yet.
    pub uid: u32,
    /// UIDVALIDITY of `folder` when `uid` was read; 0 = unknown (queued
    /// before this was recorded). `uid` counts only under this value.
    #[serde(default)]
    pub uidvalidity: u32,
    #[serde(with = "flag_bits")]
    pub flags: Flags,
    pub labels: Vec<String>,
}

mod flag_bits {
    use super::Flags;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(f: &Flags, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u32(f.bits())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Flags, D::Error> {
        Ok(Flags::from_bits_truncate(u32::deserialize(d)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub id: OpId,
    pub kind: OpKind,
    pub thrid: u64,
    pub messages: Vec<Prior>,
    pub attempts: u32,
    /// Queued by an Undo: Restore, NotSpam and Unarchive put each message
    /// back as its prior state says (add `\Inbox` only where it was).
    pub exact: bool,
    /// For an exact op: the state each message must end in (folder, and
    /// `\Inbox` in the labels only where it belongs). `messages` stays the
    /// state to revert to on failure. Empty for other ops.
    pub targets: Vec<Prior>,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    thrid: u64,
    messages: Vec<Prior>,
    #[serde(default)]
    exact: bool,
    #[serde(default)]
    targets: Vec<Prior>,
}

/// `kv` key holding the last op id handed out.
const LAST_OP_ID_KEY: &str = "last_op_id";

/// An op id never used before. A finished op's row is deleted, and SQLite
/// would give its id to the next op: an Undo would then reach another
/// conversation.
fn next_op_id(tx: &Transaction) -> Result<OpId> {
    let last: i64 = tx.query_row(
        "SELECT max(COALESCE((SELECT max(id) FROM ops), 0),
                    COALESCE((SELECT CAST(value AS INTEGER) FROM kv WHERE key = ?1), 0))",
        [LAST_OP_ID_KEY],
        |r| r.get(0),
    )?;
    let id = last + 1;
    tx.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![LAST_OP_ID_KEY, id.to_string()],
    )?;
    Ok(id)
}

/// Queues an op inside the caller's transaction, so the local change and
/// its op commit together.
pub(crate) fn enqueue_op(
    tx: &Transaction,
    acct: AccountId,
    kind: OpKind,
    thrid: u64,
    messages: &[Prior],
    targets: Option<&[Prior]>,
) -> Result<OpId> {
    let payload = serde_json::to_string(&Payload {
        thrid,
        messages: messages.to_vec(),
        exact: targets.is_some(),
        targets: targets.unwrap_or_default().to_vec(),
    })
    .map_err(|e| CoreError::Parse(format!("op payload: {e}")))?;
    let id = next_op_id(tx)?;
    tx.execute(
        "INSERT INTO ops (id, account_id, kind, payload, state)
         VALUES (?1, ?2, ?3, ?4, 'queued')",
        params![id, acct, kind.as_str(), payload],
    )?;
    Ok(id)
}

#[cfg(any(test, feature = "testing"))]
impl Store {
    /// Test entry point to [`enqueue_op`], in its own transaction.
    pub fn enqueue_op_for_test(
        &mut self,
        acct: AccountId,
        kind: OpKind,
        thrid: u64,
        messages: &[Prior],
    ) -> Result<OpId> {
        let tx = write_tx(&mut self.conn)?;
        let id = enqueue_op(&tx, acct, kind, thrid, messages, None)?;
        tx.commit()?;
        Ok(id)
    }
}

impl Store {
    /// Queued ops whose retry time has come, oldest first. Fails as a
    /// whole if one payload cannot be read; the runner uses
    /// [`Store::due_ops_lenient`] instead.
    pub fn due_ops(&self, acct: AccountId, now: i64) -> Result<Vec<Op>> {
        self.due_ops_lenient(acct, now)?
            .into_iter()
            .map(|r| r.map_err(|(_, e)| CoreError::Parse(e)))
            .collect()
    }

    /// Like [`Store::due_ops`], but a row whose kind or payload cannot be
    /// read comes back as `Err((id, reason))` and the others still load.
    pub fn due_ops_lenient(
        &self,
        acct: AccountId,
        now: i64,
    ) -> Result<Vec<std::result::Result<Op, (OpId, String)>>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, kind, payload, attempts FROM ops
             WHERE account_id = ?1 AND state = 'queued'
               AND (next_attempt_at IS NULL OR next_attempt_at <= ?2)
             ORDER BY id",
        )?;
        let rows = stmt.query_map(params![acct, now], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, u32>(3)?,
            ))
        })?;
        let mut ops = Vec::new();
        for row in rows {
            let (id, kind, payload, attempts) = row?;
            let parsed = serde_json::from_str::<Payload>(&payload)
                .map_err(|e| format!("op {id} payload: {e}"))
                .and_then(|p| {
                    let kind = OpKind::parse(&kind).map_err(|e| format!("op {id}: {e}"))?;
                    Ok(Op {
                        id,
                        kind,
                        thrid: p.thrid,
                        messages: p.messages,
                        attempts,
                        exact: p.exact,
                        targets: p.targets,
                    })
                });
            ops.push(parsed.map_err(|e| (id, e)));
        }
        Ok(ops)
    }

    /// Marks a queued op `running`. `false`: the op is gone or no longer
    /// queued (an Undo dropped it); the runner must skip it.
    pub fn start_op(&mut self, id: OpId) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE ops SET state = 'running' WHERE id = ?1 AND state = 'queued'",
            [id],
        )? > 0)
    }

    /// The op reached Gmail: forget it.
    pub fn finish_op(&mut self, id: OpId) -> Result<()> {
        self.conn.execute("DELETE FROM ops WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The op reached Gmail: record the UIDs it learned and forget the op,
    /// in one transaction. `uids` are `(gm_msgid, folder, uid)`; a row that
    /// is no longer in that folder is left alone, like [`Store::set_uid`].
    pub fn finish_op_with_uids(
        &mut self,
        acct: AccountId,
        id: OpId,
        uids: &[(u64, FolderId, u32)],
    ) -> Result<()> {
        let tx = write_tx(&mut self.conn)?;
        for (msgid, folder, uid) in uids {
            tx.execute(
                "UPDATE messages SET uid = ?4
                 WHERE account_id = ?1 AND gm_msgid = ?2 AND folder_id = ?3",
                params![acct, *msgid as i64, folder, uid],
            )?;
        }
        tx.execute("DELETE FROM ops WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Transient failure: back to `queued`, to run again at `next_at`.
    pub fn retry_op(&mut self, id: OpId, err: &str, next_at: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE ops SET state = 'queued', attempts = attempts + 1,
                            last_error = ?2, next_attempt_at = ?3
             WHERE id = ?1",
            params![id, err, next_at],
        )?;
        Ok(())
    }

    /// Permanent failure: keep the row, stop retrying.
    pub fn fail_op_row(&mut self, id: OpId, err: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE ops SET state = 'failed', last_error = ?2 WHERE id = ?1",
            params![id, err],
        )?;
        Ok(())
    }

    /// After a crash or quit: ops left `running` go back to `queued`.
    pub fn requeue_running(&mut self, acct: AccountId) -> Result<u32> {
        Ok(self.conn.execute(
            "UPDATE ops SET state = 'queued' WHERE account_id = ?1 AND state = 'running'",
            [acct],
        )? as u32)
    }

    /// Messages touched by `queued` or `running` ops.
    pub fn pending_msgids(&self, acct: AccountId) -> Result<HashSet<u64>> {
        pending_in(&self.conn, acct)
    }

    /// `(pending, failed)` op counts.
    pub fn op_counts(&self, acct: AccountId) -> Result<(u32, u32)> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(state IN ('queued', 'running')), 0),
                    COALESCE(SUM(state = 'failed'), 0)
             FROM ops WHERE account_id = ?1",
            [acct],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Actions and sends that wait, run or have failed: failed ones first,
    /// then the newest first. A failed send counts until its draft is sent
    /// again or gone. Only reads.
    pub fn unfinished(&self, acct: AccountId) -> Result<Vec<Unfinished>> {
        // Failing for good does not raise `attempts`, so it is added here.
        let mut stmt = self.conn.prepare(
            "SELECT kind, state = 'failed' AS failed, created_at,
                    attempts + (state = 'failed'), last_error, id
             FROM ops WHERE account_id = ?1
             UNION ALL
             SELECT 'send', state = 'failed', created_at,
                    attempts + (state = 'failed'), last_error, id
             FROM outbox o WHERE account_id = ?1
               AND (state IN ('scheduled', 'sending')
                    OR state = 'failed'
                       AND EXISTS (SELECT 1 FROM drafts d WHERE d.id = o.draft_id)
                       AND NOT EXISTS (SELECT 1 FROM outbox n
                                       WHERE n.draft_id = o.draft_id AND n.id > o.id
                                         AND n.state <> 'cancelled'))
             ORDER BY failed DESC, created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([acct], |r| {
            Ok(Unfinished {
                kind: r.get(0)?,
                failed: r.get(1)?,
                created_at: r.get(2)?,
                attempts: r.get(3)?,
                error: r.get::<_, Option<String>>(4)?.map(|e| short_error(&e)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes failed ops created before `older_than` (Unix seconds).
    pub fn prune_failed(&mut self, acct: AccountId, older_than: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM ops WHERE account_id = ?1 AND state = 'failed' AND created_at < ?2",
            params![acct, older_than],
        )?;
        Ok(())
    }

    pub fn op_state(&self, id: OpId) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT state FROM ops WHERE id = ?1", [id], |r| r.get(0))
            .optional()?)
    }
}

/// What the user asked for, before it is bound to a scope's messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Archive,
    Trash,
    Spam,
    NotSpam,
    Restore,
    DeleteForever,
    MarkRead,
    MarkUnread,
    /// Stars the newest message of the conversation, as Gmail does.
    Star,
    /// Takes the star off every message of the conversation.
    Unstar,
}

impl Action {
    fn kind(self) -> OpKind {
        match self {
            Action::Archive => OpKind::Archive,
            Action::Trash => OpKind::Trash,
            Action::Spam => OpKind::Spam,
            Action::NotSpam => OpKind::NotSpam,
            Action::Restore => OpKind::Restore,
            Action::DeleteForever => OpKind::DeleteForever,
            Action::MarkRead => OpKind::SetSeen(true),
            Action::MarkUnread => OpKind::SetSeen(false),
            Action::Star => OpKind::SetStarred(true),
            Action::Unstar => OpKind::SetStarred(false),
        }
    }
}

/// Result of a local apply: the queued ops and the threads whose summary
/// changed (the UI refreshes these).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    pub ops: Vec<OpId>,
    pub threads: Vec<u64>,
}

/// What a recent action did: kept in memory so Undo works after the op
/// finished and its row is gone.
pub(super) struct UndoEntry {
    acct: AccountId,
    op: OpId,
    kind: OpKind,
    thrid: u64,
    messages: Vec<Prior>,
}

const UNDO_LOG_MAX: usize = 32;

fn inverse(kind: OpKind) -> Option<OpKind> {
    Some(match kind {
        OpKind::Archive => OpKind::Unarchive,
        OpKind::Unarchive => OpKind::Archive,
        OpKind::Trash => OpKind::Restore,
        OpKind::Restore => OpKind::Trash,
        OpKind::Spam => OpKind::NotSpam,
        OpKind::NotSpam => OpKind::Spam,
        OpKind::SetSeen(b) => OpKind::SetSeen(!b),
        OpKind::SetStarred(b) => OpKind::SetStarred(!b),
        OpKind::DeleteForever => return None,
    })
}

/// A message row picked for an action.
struct Picked {
    row: i64,
    prior: Prior,
}

fn picked_from_row(tx: &Transaction, r: &rusqlite::Row) -> Result<Picked> {
    let row: i64 = r.get(0)?;
    Ok(Picked {
        row,
        prior: Prior {
            gm_msgid: r.get::<_, i64>(1)? as u64,
            folder: r.get(2)?,
            uid: r.get(3)?,
            uidvalidity: r.get(5)?,
            flags: Flags::from_bits_truncate(r.get(4)?),
            labels: labels_of(tx, row)?,
        },
    })
}

/// Message rows with their folder's UIDVALIDITY (alias `m`).
const PICK: &str = "SELECT m.id, m.gm_msgid, m.folder_id, m.uid, m.flags, f.uidvalidity
                    FROM messages m JOIN folders f ON f.id = m.folder_id";

fn pick_in_folder(
    tx: &Transaction,
    acct: AccountId,
    thrid: u64,
    folder: FolderId,
) -> Result<Vec<Picked>> {
    let mut stmt = tx.prepare_cached(&format!(
        "{PICK} WHERE m.account_id = ?1 AND m.gm_thrid = ?2 AND m.folder_id = ?3 ORDER BY m.id"
    ))?;
    let mut rows = stmt.query(params![acct, thrid as i64, folder])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(picked_from_row(tx, r)?);
    }
    Ok(out)
}

/// The newest message of the thread in `folder`; a draft only if there is
/// nothing else.
fn pick_newest(
    tx: &Transaction,
    acct: AccountId,
    thrid: u64,
    folder: FolderId,
) -> Result<Option<Picked>> {
    let mut stmt = tx.prepare_cached(&format!(
        "{PICK} WHERE m.account_id = ?1 AND m.gm_thrid = ?2 AND m.folder_id = ?3
         ORDER BY EXISTS (SELECT 1 FROM message_labels ml JOIN labels l ON l.id = ml.label_id
                          WHERE ml.message_id = m.id AND l.name = '\\Draft'),
                  m.internal_date DESC, m.id DESC
         LIMIT 1"
    ))?;
    let mut rows = stmt.query(params![acct, thrid as i64, folder])?;
    rows.next()?.map(|r| picked_from_row(tx, r)).transpose()
}

fn pick_by_msgid(tx: &Transaction, acct: AccountId, gm_msgid: u64) -> Result<Option<Picked>> {
    let mut stmt = tx.prepare_cached(&format!(
        "{PICK} WHERE m.account_id = ?1 AND m.gm_msgid = ?2"
    ))?;
    let mut rows = stmt.query(params![acct, gm_msgid as i64])?;
    rows.next()?.map(|r| picked_from_row(tx, r)).transpose()
}

fn pick_by_msgids(tx: &Transaction, acct: AccountId, priors: &[Prior]) -> Result<Vec<Picked>> {
    let mut out = Vec::new();
    for p in priors {
        out.extend(pick_by_msgid(tx, acct, p.gm_msgid)?);
    }
    Ok(out)
}

/// Drops the messages whose flag is already as `kind` wants it.
fn keep_changing(picked: &mut Vec<Picked>, kind: OpKind) {
    let (flag, on) = match kind {
        OpKind::SetSeen(on) => (Flags::SEEN, on),
        OpKind::SetStarred(on) => (Flags::FLAGGED, on),
        _ => return,
    };
    picked.retain(|p| p.prior.flags.contains(flag) != on);
}

fn pick_unread_in_thread(tx: &Transaction, acct: AccountId, thrid: u64) -> Result<Vec<Picked>> {
    let mut stmt = tx.prepare_cached(&format!(
        "{PICK} WHERE m.account_id = ?1 AND m.gm_thrid = ?2 AND (m.flags & 1) = 0 ORDER BY m.id"
    ))?;
    let mut rows = stmt.query(params![acct, thrid as i64])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(picked_from_row(tx, r)?);
    }
    Ok(out)
}

fn thread_of(tx: &Transaction, row: i64) -> Result<i64> {
    Ok(
        tx.query_row("SELECT gm_thrid FROM messages WHERE id = ?1", [row], |r| {
            r.get(0)
        })?,
    )
}

/// The folder with this special use; created if the account never synced it.
fn special_folder(tx: &Transaction, acct: AccountId, special_use: &str) -> Result<FolderId> {
    tx.execute(
        "INSERT INTO folders (account_id, path, special_use) VALUES (?1, ?2, ?2)
         ON CONFLICT (account_id, path) DO NOTHING",
        params![acct, special_use],
    )?;
    Ok(tx.query_row(
        "SELECT id FROM folders WHERE account_id = ?1 AND path = ?2",
        params![acct, special_use],
        |r| r.get(0),
    )?)
}

fn add_label(tx: &Transaction, acct: AccountId, row: i64, name: &str) -> Result<()> {
    let mut labels = labels_of(tx, row)?;
    if !labels.iter().any(|l| l == name) {
        labels.push(name.to_string());
        set_labels(tx, acct, row, &labels)?;
    }
    Ok(())
}

fn remove_label(tx: &Transaction, acct: AccountId, row: i64, name: &str) -> Result<()> {
    let labels: Vec<String> = labels_of(tx, row)?
        .into_iter()
        .filter(|l| l != name)
        .collect();
    set_labels(tx, acct, row, &labels)
}

fn set_flag(tx: &Transaction, row: i64, flag: Flags, on: bool) -> Result<()> {
    tx.execute(
        "UPDATE messages SET flags = CASE WHEN ?2 THEN flags | ?3 ELSE flags & ~?3 END
         WHERE id = ?1",
        params![row, on, flag.bits()],
    )?;
    Ok(())
}

/// Changes the picked rows the way `kind` will change them in Gmail.
///
/// `exact` (set by Undo) holds the messages' state before the undone
/// action: Unarchive, Restore and NotSpam then put each message back to
/// that state instead of adding `\Inbox` to all of them.
fn apply_local(
    tx: &Transaction,
    acct: AccountId,
    kind: OpKind,
    rows: &[Picked],
    exact: Option<&[Prior]>,
) -> Result<()> {
    for p in rows {
        let row = p.row;
        let original = exact.and_then(|e| e.iter().find(|x| x.gm_msgid == p.prior.gm_msgid));
        let had_inbox = |o: &Prior| o.labels.iter().any(|l| l == "\\Inbox");
        match kind {
            OpKind::Archive => {
                remove_label(tx, acct, row, "\\Inbox")?;
            }
            OpKind::Unarchive => {
                if original.is_none_or(had_inbox) {
                    add_label(tx, acct, row, "\\Inbox")?;
                }
            }
            OpKind::Trash | OpKind::Spam => {
                let su = if kind == OpKind::Trash {
                    "\\Trash"
                } else {
                    "\\Junk"
                };
                let folder = special_folder(tx, acct, su)?;
                tx.execute(
                    "UPDATE messages SET folder_id = ?2, uid = 0 WHERE id = ?1",
                    params![row, folder],
                )?;
                // Gmail drops \Inbox on the move; the Inbox view lists by
                // label, so drop it here too. Undo restores it from the prior.
                remove_label(tx, acct, row, "\\Inbox")?;
            }
            OpKind::Restore | OpKind::NotSpam => {
                let folder = match original {
                    Some(o) => o.folder,
                    None => special_folder(tx, acct, "\\All")?,
                };
                tx.execute(
                    "UPDATE messages SET folder_id = ?2, uid = 0 WHERE id = ?1",
                    params![row, folder],
                )?;
                if original.is_none_or(had_inbox) {
                    add_label(tx, acct, row, "\\Inbox")?;
                }
            }
            OpKind::DeleteForever => delete_message_row(tx, row)?,
            OpKind::SetSeen(seen) => set_flag(tx, row, Flags::SEEN, seen)?,
            OpKind::SetStarred(starred) => {
                set_flag(tx, row, Flags::FLAGGED, starred)?;
                // Gmail shows the flag as a label too, and sync stores both.
                if starred {
                    add_label(tx, acct, row, "\\Starred")?;
                } else {
                    remove_label(tx, acct, row, "\\Starred")?;
                }
            }
        }
    }
    Ok(())
}

/// [`Store::pending_msgids`] on any connection or open transaction, so sync
/// can read it inside its own transaction.
pub(super) fn pending_in(conn: &rusqlite::Connection, acct: AccountId) -> Result<HashSet<u64>> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT json_extract(m.value, '$.gm_msgid')
         FROM ops, json_each(json_extract(ops.payload, '$.messages')) AS m
         WHERE ops.account_id = ?1 AND ops.state IN ('queued', 'running')",
    )?;
    let ids = stmt
        .query_map([acct], |r| r.get::<_, i64>(0))?
        .map(|r| r.map(|v| v as u64))
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    Ok(ids)
}

fn refresh_all(tx: &Transaction, acct: AccountId, thrids: &BTreeSet<i64>) -> Result<Vec<u64>> {
    for t in thrids {
        threads::refresh(tx, acct, *t)?;
    }
    Ok(thrids.iter().map(|t| *t as u64).collect())
}

impl Store {
    /// Applies a user action to the thread's messages in `scope`'s folder
    /// and queues the op, all in one transaction. For read, unread and the
    /// star only messages whose flag would change are picked. No messages
    /// picked: nothing changes and no op is queued.
    pub fn apply_action(
        &mut self,
        acct: AccountId,
        thrid: u64,
        scope: Scope,
        action: Action,
    ) -> Result<Applied> {
        if action == Action::DeleteForever && scope == Scope::Mail {
            return Err(CoreError::Refused(
                "delete forever works only in Trash or Spam".into(),
            ));
        }
        let kind = action.kind();
        let tx = write_tx(&mut self.conn)?;
        let folder: Option<FolderId> = tx
            .query_row(
                "SELECT id FROM folders WHERE account_id = ?1 AND special_use = ?2",
                params![acct, scope.special_use()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(folder) = folder else {
            return Ok(Applied::default());
        };
        let mut picked = match action {
            Action::Star => pick_newest(&tx, acct, thrid, folder)?.into_iter().collect(),
            _ => pick_in_folder(&tx, acct, thrid, folder)?,
        };
        keep_changing(&mut picked, kind);
        let applied = queue_local(&tx, acct, kind, thrid, &picked, None)?;
        tx.commit()?;
        self.remember(applied.1);
        Ok(applied.0)
    }

    /// Marks every unread message of the thread read, in all folders, as
    /// one op. Used when a thread is opened.
    pub fn apply_mark_read_all(&mut self, acct: AccountId, thrid: u64) -> Result<Applied> {
        let tx = write_tx(&mut self.conn)?;
        let picked = pick_unread_in_thread(&tx, acct, thrid)?;
        let applied = queue_local(&tx, acct, OpKind::SetSeen(true), thrid, &picked, None)?;
        tx.commit()?;
        self.remember(applied.1);
        Ok(applied.0)
    }

    /// Puts a star on one message or takes it off.
    pub fn apply_star(&mut self, acct: AccountId, gm_msgid: u64, on: bool) -> Result<Applied> {
        let kind = OpKind::SetStarred(on);
        let tx = write_tx(&mut self.conn)?;
        let mut picked: Vec<Picked> = pick_by_msgid(&tx, acct, gm_msgid)?.into_iter().collect();
        keep_changing(&mut picked, kind);
        let thrid = match picked.first() {
            Some(p) => thread_of(&tx, p.row)? as u64,
            None => return Ok(Applied::default()),
        };
        let applied = queue_local(&tx, acct, kind, thrid, &picked, None)?;
        tx.commit()?;
        self.remember(applied.1);
        Ok(applied.0)
    }

    fn remember(&mut self, entry: Option<UndoEntry>) {
        if let Some(e) = entry {
            self.undo_log.push(e);
            if self.undo_log.len() > UNDO_LOG_MAX {
                self.undo_log.remove(0);
            }
        }
    }

    /// Puts folder, uid, flags and labels of the messages back as in
    /// `priors`. A UID read under another UIDVALIDITY than the folder's
    /// now comes back as 0. Rows that no longer exist (deleted forever)
    /// stay gone.
    /// Returns the touched threads.
    pub fn revert_messages(&mut self, acct: AccountId, priors: &[Prior]) -> Result<Vec<u64>> {
        let tx = write_tx(&mut self.conn)?;
        let out = revert_in(&tx, acct, priors)?;
        tx.commit()?;
        Ok(out)
    }

    /// Takes back actions. A queued op is dropped and its messages put
    /// back; a running or finished op gets the inverse op queued after the
    /// inverse local change; a failed op is left alone.
    pub fn undo(&mut self, acct: AccountId, ops: &[OpId]) -> Result<Applied> {
        let tx = write_tx(&mut self.conn)?;
        let mut applied = Applied::default();
        let mut threads_touched = BTreeSet::new();
        let mut used = Vec::new();
        for &id in ops {
            let row: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT state, kind, payload FROM ops WHERE id = ?1 AND account_id = ?2",
                    params![id, acct],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (state, kind, thrid, messages) = match row {
                Some((state, kind, payload)) => {
                    let p: Payload = serde_json::from_str(&payload)
                        .map_err(|e| CoreError::Parse(format!("op {id} payload: {e}")))?;
                    (Some(state), OpKind::parse(&kind)?, p.thrid, p.messages)
                }
                None => match self.undo_log.iter().find(|e| e.op == id && e.acct == acct) {
                    Some(e) => (None, e.kind, e.thrid, e.messages.clone()),
                    None => continue,
                },
            };
            used.push(id);
            match state.as_deref() {
                Some("failed") => {}
                Some("queued") => {
                    tx.execute("DELETE FROM ops WHERE id = ?1", [id])?;
                    for t in revert_in(&tx, acct, &messages)? {
                        threads_touched.insert(t as i64);
                    }
                }
                _ => {
                    let Some(inv) = inverse(kind) else { continue };
                    let picked = pick_by_msgids(&tx, acct, &messages)?;
                    if picked.is_empty() {
                        continue;
                    }
                    let (a, _) = queue_local(&tx, acct, inv, thrid, &picked, Some(&messages))?;
                    applied.ops.extend(a.ops);
                    threads_touched.extend(a.threads.iter().map(|t| *t as i64));
                }
            }
        }
        let mut thrids: Vec<u64> = refresh_all(&tx, acct, &threads_touched)?;
        thrids.sort_unstable();
        applied.threads = thrids;
        tx.commit()?;
        self.undo_log.retain(|e| !used.contains(&e.op));
        Ok(applied)
    }

    /// Records the real UID once Gmail told it (after a move, UID was 0).
    /// Only if the row is still in `folder`: an Undo may have moved it on.
    /// Returns whether a row changed.
    pub fn set_uid(
        &mut self,
        acct: AccountId,
        gm_msgid: u64,
        folder: FolderId,
        uid: u32,
    ) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE messages SET uid = ?4
             WHERE account_id = ?1 AND gm_msgid = ?2 AND folder_id = ?3",
            params![acct, gm_msgid as i64, folder, uid],
        )? > 0)
    }
}

/// Local change, op and thread refresh for already picked rows. Returns
/// the applied summary and the journal entry for Undo (None: nothing picked).
fn queue_local(
    tx: &Transaction,
    acct: AccountId,
    kind: OpKind,
    thrid: u64,
    picked: &[Picked],
    exact: Option<&[Prior]>,
) -> Result<(Applied, Option<UndoEntry>)> {
    if picked.is_empty() {
        return Ok((Applied::default(), None));
    }
    let priors: Vec<Prior> = picked.iter().map(|p| p.prior.clone()).collect();
    let mut touched = BTreeSet::new();
    for p in picked {
        touched.insert(thread_of(tx, p.row)?);
    }
    apply_local(tx, acct, kind, picked, exact)?;
    let targets: Option<Vec<Prior>> = exact.map(|e| {
        e.iter()
            .filter(|o| priors.iter().any(|p| p.gm_msgid == o.gm_msgid))
            .cloned()
            .collect()
    });
    let op = enqueue_op(tx, acct, kind, thrid, &priors, targets.as_deref())?;
    let threads = refresh_all(tx, acct, &touched)?;
    Ok((
        Applied {
            ops: vec![op],
            threads,
        },
        Some(UndoEntry {
            acct,
            op,
            kind,
            thrid,
            messages: priors,
        }),
    ))
}

fn revert_in(tx: &Transaction, acct: AccountId, priors: &[Prior]) -> Result<Vec<u64>> {
    let mut touched = BTreeSet::new();
    for p in pick_by_msgids(tx, acct, priors)? {
        let Some(prior) = priors.iter().find(|x| x.gm_msgid == p.prior.gm_msgid) else {
            continue;
        };
        // The prior UID counts only under the UIDVALIDITY it was read with.
        let now: u32 = tx.query_row(
            "SELECT uidvalidity FROM folders WHERE id = ?1",
            [prior.folder],
            |r| r.get(0),
        )?;
        let uid = if prior.uidvalidity == now {
            prior.uid
        } else {
            0
        };
        tx.execute(
            "UPDATE messages SET folder_id = ?2, uid = ?3, flags = ?4 WHERE id = ?1",
            params![p.row, prior.folder, uid, prior.flags.bits()],
        )?;
        set_labels(tx, acct, p.row, &prior.labels)?;
        touched.insert(thread_of(tx, p.row)?);
    }
    refresh_all(tx, acct, &touched)
}
