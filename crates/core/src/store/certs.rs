//! The certificates that mail to other people is encrypted to.

use super::Store;
use crate::{AccountId, Result};
use rusqlite::params;

/// A certificate of someone else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownCert {
    /// In lower case.
    pub email: String,
    pub der: Vec<u8>,
    /// The user said that it is right; else the system did.
    pub by_user: bool,
}

impl Store {
    pub fn add_cert(&mut self, acct: AccountId, c: &KnownCert) -> Result<()> {
        self.conn.execute(
            "INSERT INTO smime_certs(account_id, email, der, by_user) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET by_user = by_user OR excluded.by_user
             WHERE by_user <> (by_user OR excluded.by_user)",
            params![acct, c.email.to_lowercase(), c.der, c.by_user],
        )?;
        Ok(())
    }

    /// Of one address, or of everyone.
    pub fn certs(&self, acct: AccountId, email: Option<&str>) -> Result<Vec<KnownCert>> {
        let mut stmt = self.conn.prepare(
            "SELECT email, der, by_user FROM smime_certs
             WHERE account_id = ?1 AND (?2 IS NULL OR email = ?2) ORDER BY email, der",
        )?;
        let rows = stmt.query_map(params![acct, email.map(str::to_lowercase)], |r| {
            Ok(KnownCert {
                email: r.get(0)?,
                der: r.get(1)?,
                by_user: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn forget_certs(&mut self, acct: AccountId, email: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM smime_certs WHERE account_id = ?1 AND email = ?2",
            params![acct, email],
        )?;
        Ok(())
    }
}
