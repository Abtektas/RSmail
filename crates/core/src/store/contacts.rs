//! Address suggestions for the compose fields, from stored mail.

use super::Store;
use crate::compose::prefill::addr_key;
use crate::{AccountId, Result};
use rusqlite::params;
use std::collections::HashMap;

impl Store {
    /// Addresses seen in From, To or Cc whose address or display name starts
    /// with `prefix` (case-insensitive), most used first, then most recent.
    /// `me` is never suggested.
    pub fn address_suggestions(
        &self,
        acct: AccountId,
        me: &str,
        prefix: &str,
        limit: u32,
    ) -> Result<Vec<String>> {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let esc = prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let (start, inner) = (format!("{esc}%"), format!("%<{esc}%"));
        let mut stmt = self.conn.prepare(
            "WITH a(addr, date) AS (
                 SELECT from_addr, internal_date FROM messages WHERE account_id = ?1
                 UNION ALL
                 SELECT j.value, m.internal_date FROM messages m, json_each(m.to_json) j
                  WHERE m.account_id = ?1
                 UNION ALL
                 SELECT j.value, m.internal_date FROM messages m, json_each(m.cc_json) j
                  WHERE m.account_id = ?1)
             SELECT addr, date FROM a
             WHERE addr LIKE ?2 ESCAPE '\\' OR addr LIKE ?3 ESCAPE '\\'",
        )?;
        let rows = stmt.query_map(params![acct, start, inner], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let me = addr_key(me);
        // key -> (uses, latest date, display form of the latest use)
        let mut seen: HashMap<String, (u32, i64, String)> = HashMap::new();
        for row in rows {
            let (addr, date) = row?;
            let key = addr_key(&addr);
            if key.is_empty() || key == me {
                continue;
            }
            let e = seen.entry(key).or_insert((0, i64::MIN, String::new()));
            e.0 += 1;
            // Prefer a form with a display name over a bare address.
            let named = addr.contains('<') && !addr.trim_start().starts_with('<');
            let had_name = e.2.contains('<');
            if date > e.1 && (named || !had_name) || (named && !had_name) {
                e.2 = addr.trim().to_owned();
            }
            e.1 = e.1.max(date);
        }
        let mut out: Vec<_> = seen.into_values().collect();
        out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        Ok(out
            .into_iter()
            .take(limit as usize)
            .map(|(_, _, addr)| addr)
            .collect())
    }
}
