//! Kept translations, so that a mail is translated once.

use super::Store;
use crate::render::Texts;
use crate::{AccountId, CoreError, Result};
use rusqlite::{OptionalExtension, params};

impl Store {
    /// The kept translation of a message into `target`. `None` when there is
    /// none, or when it was made from another language or by another
    /// `version` of the translator.
    pub fn translation(
        &self,
        acct: AccountId,
        gm_msgid: u64,
        source: &str,
        target: &str,
        version: u32,
    ) -> Result<Option<Texts>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT t.texts FROM translations t JOIN messages m ON m.id = t.message_id
                 WHERE m.account_id = ?1 AND m.gm_msgid = ?2
                   AND t.target = ?3 AND t.source = ?4 AND t.version = ?5",
                params![acct, gm_msgid as i64, target, source, version],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|j| serde_json::from_str(&j))
            .transpose()
            .map_err(|_| CoreError::Parse("stored translation".into()))
    }

    /// Keeps a translation in place of an older one into `target`. Does
    /// nothing if the message was deleted while it was translated.
    pub fn save_translation(
        &mut self,
        acct: AccountId,
        gm_msgid: u64,
        source: &str,
        target: &str,
        version: u32,
        texts: &Texts,
    ) -> Result<()> {
        let json = serde_json::to_string(texts)
            .map_err(|_| CoreError::Parse("translation to store".into()))?;
        self.conn.execute(
            "INSERT OR REPLACE INTO translations (message_id, target, source, version, texts)
             SELECT id, ?3, ?4, ?5, ?6 FROM messages WHERE account_id = ?1 AND gm_msgid = ?2",
            params![acct, gm_msgid as i64, target, source, version, json],
        )?;
        Ok(())
    }

    /// Deletes every kept translation.
    pub fn clear_translations(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM translations", [])?;
        Ok(())
    }
}
