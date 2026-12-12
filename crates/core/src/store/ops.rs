//! Persistent queue of user actions waiting for Gmail.
//!
//! An op is one action on one thread's messages in one folder scope. Rows
//! live in the `ops` table with state `queued`, `running` or `failed`; a
//! finished op is deleted. The queue is fed by the local apply step and
//! drained by the op runner.

use super::{Flags, Store};
use crate::{AccountId, CoreError, FolderId, Result};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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
            other => return Err(CoreError::Parse(format!("unknown op kind {other:?}"))),
        })
    }
}

/// State of one message before the action: what the op acts on, and what
/// an undo restores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prior {
    pub gm_msgid: u64,
    pub folder: FolderId,
    /// 0 = UID not known yet.
    pub uid: u32,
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
}

#[derive(Serialize, Deserialize)]
struct Payload {
    thrid: u64,
    messages: Vec<Prior>,
}

/// Queues an op inside the caller's transaction, so the local change and
/// its op commit together.
pub(crate) fn enqueue_op(
    tx: &Transaction,
    acct: AccountId,
    kind: OpKind,
    thrid: u64,
    messages: &[Prior],
) -> Result<OpId> {
    let payload = serde_json::to_string(&Payload {
        thrid,
        messages: messages.to_vec(),
    })
    .map_err(|e| CoreError::Parse(format!("op payload: {e}")))?;
    tx.execute(
        "INSERT INTO ops (account_id, kind, payload, state) VALUES (?1, ?2, ?3, 'queued')",
        params![acct, kind.as_str(), payload],
    )?;
    Ok(tx.last_insert_rowid())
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
        let tx = self.conn.transaction()?;
        let id = enqueue_op(&tx, acct, kind, thrid, messages)?;
        tx.commit()?;
        Ok(id)
    }
}

impl Store {
    /// Queued ops whose retry time has come, oldest first.
    pub fn due_ops(&self, acct: AccountId, now: i64) -> Result<Vec<Op>> {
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
            let p: Payload = serde_json::from_str(&payload)
                .map_err(|e| CoreError::Parse(format!("op {id} payload: {e}")))?;
            ops.push(Op {
                id,
                kind: OpKind::parse(&kind)?,
                thrid: p.thrid,
                messages: p.messages,
                attempts,
            });
        }
        Ok(ops)
    }

    pub fn start_op(&mut self, id: OpId) -> Result<()> {
        self.conn
            .execute("UPDATE ops SET state = 'running' WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The op reached Gmail: forget it.
    pub fn finish_op(&mut self, id: OpId) -> Result<()> {
        self.conn.execute("DELETE FROM ops WHERE id = ?1", [id])?;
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
        let mut stmt = self.conn.prepare_cached(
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

    /// Deletes failed ops created before `older_than` (Unix seconds).
    pub fn prune_failed(&mut self, acct: AccountId, older_than: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM ops WHERE account_id = ?1 AND state = 'failed' AND created_at < ?2",
            params![acct, older_than],
        )?;
        Ok(())
    }

    pub fn op_state(&self, id: OpId) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row("SELECT state FROM ops WHERE id = ?1", [id], |r| r.get(0))
            .optional()?)
    }
}
