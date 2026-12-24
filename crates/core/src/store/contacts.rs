//! Address suggestions for the compose fields, from stored mail.

use super::Store;
use crate::compose::mime::parse_address;
use crate::compose::prefill::{addr_key, mailbox_key};
use crate::{AccountId, Result};
use rusqlite::params;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

impl Store {
    /// `me` with the display name of the newest sent mail that has one:
    /// `Name <me>`, or just `me`. Only mail Gmail labels `\Sent` counts:
    /// anyone can put this address in the From of a mail they send here.
    pub fn sender_address(&self, acct: AccountId, me: &str) -> Result<String> {
        let mut stmt = self.conn.prepare(
            "SELECT m.from_addr FROM messages m
             JOIN message_labels ml ON ml.message_id = m.id
             JOIN labels l ON l.id = ml.label_id
             WHERE m.account_id = ?1 AND l.name = '\\Sent'
             ORDER BY m.internal_date DESC, m.id DESC",
        )?;
        let rows = stmt.query_map([acct], |r| r.get::<_, String>(0))?;
        for row in rows {
            if let Some((name, email)) = parse_address(&row?)
                && mailbox_key(&email) == mailbox_key(me)
                && !name.is_empty()
                && mailbox_key(&name) != mailbox_key(me)
            {
                return Ok(format!("{name} <{me}>"));
            }
        }
        Ok(me.to_owned())
    }

    /// Addresses seen in From, To or Cc whose address or display name starts
    /// with `prefix` (case-insensitive): first those the user wrote to most,
    /// then those seen most, then the most recent. A mail counts once for an
    /// address, and mail in Spam and Trash does not count: a stranger decides
    /// what stands in the headers. `me` is never suggested.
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
            "WITH mail AS (
                 SELECT m.id, m.internal_date AS date, m.from_addr, m.to_json, m.cc_json
                 FROM messages m JOIN folders f ON f.id = m.folder_id
                 WHERE m.account_id = ?1
                   AND coalesce(f.special_use, '') NOT IN ('\\Junk', '\\Trash')),
             a(id, addr, date) AS (
                 SELECT id, from_addr, date FROM mail
                 UNION ALL
                 SELECT mail.id, j.value, date FROM mail, json_each(to_json) j
                 UNION ALL
                 SELECT mail.id, j.value, date FROM mail, json_each(cc_json) j)
             SELECT id, addr, date, id IN (
                 SELECT ml.message_id FROM message_labels ml
                 JOIN labels l ON l.id = ml.label_id
                 WHERE l.account_id = ?1 AND l.name = '\\Sent')
             FROM a
             WHERE addr LIKE ?2 ESCAPE '\\' OR addr LIKE ?3 ESCAPE '\\'",
        )?;
        let rows = stmt.query_map(params![acct, start, inner], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?))
        })?;
        let me = mailbox_key(me);
        let typed = prefix.to_lowercase();
        let mut seen: HashMap<String, Contact> = HashMap::new();
        for row in rows {
            let (id, addr, date, sent): (i64, _, i64, bool) = row?;
            let shown = shown_address(&addr);
            let key = addr_key(&shown);
            if key.is_empty()
                || mailbox_key(&shown) == me
                || !(key.starts_with(&typed) || shown.to_lowercase().starts_with(&typed))
            {
                continue;
            }
            let c = seen.entry(key).or_default();
            c.mails.insert(id);
            if sent {
                c.written.insert(id);
            }
            // Prefer a form with a display name over a bare address.
            let named = shown.contains('<') && !shown.starts_with('<');
            let had_name = c.shown.contains('<');
            if date > c.latest && (named || !had_name) || (named && !had_name) {
                c.shown = shown;
            }
            c.latest = c.latest.max(date);
        }
        let mut out: Vec<_> = seen.into_values().collect();
        out.sort_by_key(|c| Reverse((c.written.len(), c.mails.len(), c.latest)));
        Ok(out
            .into_iter()
            .take(limit as usize)
            .map(|c| c.shown)
            .collect())
    }
}

/// An address found in mail, for [`Store::address_suggestions`].
struct Contact {
    /// The mails that name it, and those of them the user sent.
    mails: HashSet<i64>,
    written: HashSet<i64>,
    latest: i64,
    /// As in the latest mail that names it.
    shown: String,
}

impl Default for Contact {
    fn default() -> Self {
        Contact {
            mails: HashSet::new(),
            written: HashSet::new(),
            latest: i64::MIN,
            shown: String::new(),
        }
    }
}

/// `addr` as a suggestion. A name that holds another address is left out:
/// mail goes to the last one only.
fn shown_address(addr: &str) -> String {
    match parse_address(addr) {
        Some((name, email)) if name.contains('@') && addr_key(&name) != addr_key(&email) => email,
        _ => addr.trim().to_owned(),
    }
}
