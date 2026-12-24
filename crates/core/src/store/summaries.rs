//! Kept summaries, so that a mail is summarised once.

use super::Store;
use crate::{AccountId, Result};
use rusqlite::{OptionalExtension, params};

impl Store {
    /// The kept summary of a message; `None` when there is none or another
    /// `version` made it.
    pub fn summary(&self, acct: AccountId, gm_msgid: u64, version: u32) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT s.text FROM summaries s JOIN messages m ON m.id = s.message_id
                 WHERE m.account_id = ?1 AND m.gm_msgid = ?2 AND s.version = ?3",
                params![acct, gm_msgid as i64, version],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Keeps a summary in place of an older one. Does nothing if the message
    /// was deleted while it was summarised.
    pub fn save_summary(
        &mut self,
        acct: AccountId,
        gm_msgid: u64,
        version: u32,
        text: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO summaries (message_id, version, text)
             SELECT id, ?3, ?4 FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
            params![acct, gm_msgid as i64, version, text],
        )?;
        Ok(())
    }

    /// Deletes every kept summary.
    pub fn clear_summaries(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM summaries", [])?;
        Ok(())
    }
}
