//! Local drafts. The UI autosaves them; F3b will sync them with Gmail.

use super::Store;
use crate::compose::{AttachmentRef, Draft, DraftId, DraftKind};
use crate::{AccountId, CoreError, Result};
use rusqlite::{OptionalExtension, Row, params};

const COLS: &str = "id, kind, to_json, cc_json, bcc_json, subject, html, text, in_reply_to,
                    \"references\", forward_of, attachments_json, updated_at";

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

impl Store {
    /// Inserts a draft whose `id` is `None`, otherwise updates that row.
    pub fn save_draft(&mut self, acct: AccountId, d: &Draft) -> Result<DraftId> {
        let to = serde_json::to_string(&d.to).map_err(bad)?;
        let cc = serde_json::to_string(&d.cc).map_err(bad)?;
        let bcc = serde_json::to_string(&d.bcc).map_err(bad)?;
        let atts = serde_json::to_string(&d.attachments).map_err(bad)?;
        let fwd = d.forward_of.map(|v| v as i64);
        match d.id {
            None => {
                self.conn.execute(
                    "INSERT INTO drafts(account_id, kind, to_json, cc_json, bcc_json, subject,
                         html, text, in_reply_to, \"references\", forward_of, attachments_json,
                         updated_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
                    params![
                        acct,
                        d.kind.as_str(),
                        to,
                        cc,
                        bcc,
                        d.subject,
                        d.html,
                        d.text,
                        d.in_reply_to,
                        d.references,
                        fwd,
                        atts,
                        d.updated_at
                    ],
                )?;
                Ok(DraftId(self.conn.last_insert_rowid()))
            }
            Some(id) => {
                let n = self.conn.execute(
                    "UPDATE drafts SET kind = ?3, to_json = ?4, cc_json = ?5, bcc_json = ?6,
                         subject = ?7, html = ?8, text = ?9, in_reply_to = ?10,
                         \"references\" = ?11, forward_of = ?12, attachments_json = ?13,
                         updated_at = ?14
                     WHERE id = ?1 AND account_id = ?2",
                    params![
                        id.0,
                        acct,
                        d.kind.as_str(),
                        to,
                        cc,
                        bcc,
                        d.subject,
                        d.html,
                        d.text,
                        d.in_reply_to,
                        d.references,
                        fwd,
                        atts,
                        d.updated_at
                    ],
                )?;
                if n == 0 {
                    return Err(CoreError::Parse(format!("draft {} not found", id.0)));
                }
                Ok(id)
            }
        }
    }

    pub fn get_draft(&self, acct: AccountId, id: DraftId) -> Result<Option<Draft>> {
        let raw = self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM drafts WHERE id = ?1 AND account_id = ?2"),
                params![id.0, acct],
                to_draft,
            )
            .optional()?;
        raw.map(finish).transpose()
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

    pub fn delete_draft(&mut self, acct: AccountId, id: DraftId) -> Result<()> {
        self.conn.execute(
            "DELETE FROM drafts WHERE id = ?1 AND account_id = ?2",
            params![id.0, acct],
        )?;
        Ok(())
    }
}
