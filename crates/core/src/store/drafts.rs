//! Local drafts. The UI autosaves them; `draft_sync` keeps what Gmail has.

use super::Store;
use crate::compose::mime::ComposeError;
use crate::compose::{AttachmentRef, Draft, DraftId, DraftKind, SavedDraft};
use crate::{AccountId, CoreError, Result};
use rusqlite::{Connection, OptionalExtension, Row, params};

const COLS: &str = "id, kind, to_json, cc_json, bcc_json, subject, html, text, in_reply_to,
                    \"references\", forward_of, attachments_json, updated_at, rev, from_addr,
                    removed, sign, encrypt";

fn bad(e: serde_json::Error) -> CoreError {
    CoreError::Parse(format!("draft: {e}"))
}

fn json_list(s: Option<String>) -> Result<Vec<String>> {
    match s {
        Some(s) if !s.is_empty() => serde_json::from_str(&s).map_err(bad),
        _ => Ok(Vec::new()),
    }
}

type RawDraft = (Draft, [Option<String>; 3], String);

/// Row to draft; the JSON columns are decoded in [`finish`].
fn to_draft(r: &Row<'_>) -> rusqlite::Result<RawDraft> {
    let kind: String = r.get(1)?;
    let draft = Draft {
        id: Some(DraftId(r.get(0)?)),
        kind: DraftKind::parse(&kind).unwrap_or(DraftKind::New),
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        html: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
        text: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
        in_reply_to: r.get(8)?,
        references: r.get(9)?,
        forward_of: r.get::<_, Option<i64>>(10)?.map(|v| v as u64),
        attachments: Vec::new(),
        updated_at: r.get(12)?,
        rev: r.get(13)?,
        from: r.get(14)?,
        removed: r.get(15)?,
        sign: r.get(16)?,
        encrypt: r.get(17)?,
    };
    Ok((draft, [r.get(2)?, r.get(3)?, r.get(4)?], r.get(11)?))
}

fn finish(raw: RawDraft) -> Result<Draft> {
    let (mut d, [to, cc, bcc], atts) = raw;
    d.to = json_list(to)?;
    d.cc = json_list(cc)?;
    d.bcc = json_list(bcc)?;
    d.attachments = serde_json::from_str::<Vec<AttachmentRef>>(&atts).map_err(bad)?;
    Ok(d)
}

/// An upload starts this long after the last edit.
const UPLOAD_DELAY_SECS: i64 = 10;
/// A bigger draft is uploaded only when its panel closes, so its files do
/// not go out again on every pause.
const UPLOAD_ON_CLOSE_BYTES: u64 = 5 * 1024 * 1024;

/// `kv` key of the highest draft ID given out.
const LAST_ID_KEY: &str = "last_draft_id";

/// Rough encoded size: base64 attachments plus the body.
fn encoded_size(d: &Draft) -> u64 {
    let files: u64 = d.attachments.iter().map(|a| a.size.div_ceil(3) * 4).sum();
    files + d.html.len() as u64
}

/// Whether two drafts hold the same mail (IDs, times, revisions and the
/// `removed` mark aside).
fn same_content(a: &Draft, b: &Draft) -> bool {
    let bare = |d: &Draft| Draft {
        id: None,
        updated_at: 0,
        rev: 0,
        removed: false,
        ..d.clone()
    };
    bare(a) == bare(b)
}

pub(super) fn insert(tx: &Connection, acct: AccountId, d: &Draft) -> Result<DraftId> {
    // SQLite hands out the ID of a deleted last row again. An open panel or
    // the outbox may still hold that ID, so it must not name another mail.
    let id = DraftId(tx.query_row(
        "SELECT 1 + MAX(
             COALESCE((SELECT MAX(id) FROM drafts), 0),
             COALESCE((SELECT MAX(draft_id) FROM outbox), 0),
             COALESCE((SELECT CAST(value AS INTEGER) FROM kv WHERE key = ?1), 0))",
        [LAST_ID_KEY],
        |r| r.get(0),
    )?);
    tx.execute(
        "INSERT OR REPLACE INTO kv(key, value) VALUES (?1, ?2)",
        params![LAST_ID_KEY, id.0.to_string()],
    )?;
    tx.execute(
        "INSERT INTO drafts(id, account_id, updated_at, created_at, removed)
         VALUES (?1, ?2, ?3, ?3, ?4)",
        params![id.0, acct, d.updated_at, d.removed],
    )?;
    write_content(tx, id, d)?;
    Ok(id)
}

/// Marks the files that draft `id` attaches and `kept` (the new list, as JSON)
/// does not name. [`Store::remove_unused_blobs`] deletes them later, unless
/// something else needs them.
pub(super) fn release_files(tx: &Connection, id: DraftId, kept: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO blobs (hash, size, refcount)
         SELECT DISTINCT value ->> '$.blob', 0, ?3 FROM drafts, json_each(attachments_json)
         WHERE drafts.id = ?1 AND instr(?2, value ->> '$.blob') = 0
         ON CONFLICT (hash) DO NOTHING",
        params![id.0, kept, super::DRAFT_FILE],
    )?;
    Ok(())
}

/// Deletes a draft's row and releases its files.
pub(super) fn delete_row(tx: &Connection, acct: AccountId, id: DraftId) -> Result<()> {
    release_files(tx, id, "")?;
    tx.execute(
        "DELETE FROM drafts WHERE id = ?1 AND account_id = ?2",
        params![id.0, acct],
    )?;
    Ok(())
}

pub(super) fn write_content(tx: &Connection, id: DraftId, d: &Draft) -> Result<()> {
    let json = |list: &Vec<String>| serde_json::to_string(list).map_err(bad);
    let attachments = serde_json::to_string(&d.attachments).map_err(bad)?;
    release_files(tx, id, &attachments)?;
    tx.execute(
        "UPDATE drafts SET kind = ?2, to_json = ?3, cc_json = ?4, bcc_json = ?5,
             subject = ?6, html = ?7, text = ?8, in_reply_to = ?9,
             \"references\" = ?10, forward_of = ?11, attachments_json = ?12,
             updated_at = ?13, from_addr = ?14, sign = ?15, encrypt = ?16
         WHERE id = ?1",
        params![
            id.0,
            d.kind.as_str(),
            json(&d.to)?,
            json(&d.cc)?,
            json(&d.bcc)?,
            d.subject,
            d.html,
            d.text,
            d.in_reply_to,
            d.references,
            d.forward_of.map(|v| v as i64),
            attachments,
            d.updated_at,
            d.from,
            d.sign,
            d.encrypt
        ],
    )?;
    Ok(())
}

pub(super) fn read(conn: &Connection, acct: AccountId, id: DraftId) -> Result<Option<Draft>> {
    let raw = conn
        .query_row(
            &format!("SELECT {COLS} FROM drafts WHERE id = ?1 AND account_id = ?2"),
            params![id.0, acct],
            to_draft,
        )
        .optional()?;
    raw.map(finish).transpose()
}

impl Store {
    /// Saves a draft and schedules its upload. `d.id` and `d.rev` say which
    /// saved revision the edit started from. If Gmail's version replaced
    /// that revision meanwhile, or the draft was removed, the edit is kept
    /// as a draft of its own: the returned ID is then a new one.
    pub fn save_draft(&mut self, acct: AccountId, d: &Draft) -> Result<SavedDraft> {
        let tx = super::write_tx(&mut self.conn)?;
        let current = match d.id {
            Some(id) => read(&tx, acct, id)?,
            None => None,
        };
        // Its row went when the draft was sent or deleted.
        let removed = d.id.is_some() && current.is_none();
        let saved = match current {
            Some(cur) if same_content(&cur, d) => SavedDraft {
                id: cur.id.expect("read by id"),
                rev: cur.rev,
            },
            cur => {
                let id = match cur.filter(|c| c.rev == d.rev).and_then(|c| c.id) {
                    Some(id) => {
                        write_content(&tx, id, d)?;
                        tx.execute("UPDATE drafts SET rev = rev + 1 WHERE id = ?1", [id.0])?;
                        id
                    }
                    None => {
                        let d = Draft {
                            removed: d.removed || removed,
                            ..d.clone()
                        };
                        insert(&tx, acct, &d)?
                    }
                };
                if d.encrypt {
                    super::draft_sync::keep_local(&tx, acct, id)?;
                }
                let after = (encoded_size(d) <= UPLOAD_ON_CLOSE_BYTES)
                    .then_some(d.updated_at + UPLOAD_DELAY_SECS);
                let rev = tx.query_row(
                    "UPDATE drafts SET sync_after = ?2, sync_attempts = 0, sync_error = NULL
                     WHERE id = ?1 RETURNING rev",
                    params![id.0, after],
                    |r| r.get(0),
                )?;
                SavedDraft { id, rev }
            }
        };
        tx.commit()?;
        Ok(saved)
    }

    pub fn get_draft(&self, acct: AccountId, id: DraftId) -> Result<Option<Draft>> {
        read(&self.conn, acct, id)
    }

    /// Drafts the user can still edit, newest first. A draft whose send is
    /// waiting or running is not listed.
    pub fn list_drafts(&self, acct: AccountId) -> Result<Vec<Draft>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLS} FROM drafts d
             WHERE account_id = ?1
               AND NOT EXISTS (SELECT 1 FROM outbox o
                               WHERE o.draft_id = d.id AND o.state IN ('scheduled', 'sending'))
             ORDER BY updated_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([acct], to_draft)?;
        rows.map(|r| finish(r?)).collect()
    }

    /// Deletes a draft. Its Gmail copy, if any, is due for Trash. `rev` is
    /// the revision the user saw: a newer one is not deleted.
    pub fn delete_draft(&mut self, acct: AccountId, id: DraftId, rev: i64) -> Result<()> {
        let tx = super::write_tx(&mut self.conn)?;
        if read(&tx, acct, id)?.is_some_and(|d| d.rev != rev) {
            return Err(ComposeError::Changed.into());
        }
        super::draft_sync::trash_copies(&tx, acct, id)?;
        delete_row(&tx, acct, id)?;
        tx.commit()?;
        Ok(())
    }
}
