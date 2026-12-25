//! What Graph has told us about the mailbox, seen as the three folders with
//! numbered messages that the sync engine knows from Gmail over IMAP.
//!
//! It is a cache in a file of its own: without it everything is read again.
//! The ids of messages and threads come from those of Graph alone, so they
//! stay the same then, and the mail in the main database still fits.

use crate::gmail::{FlagUpdate, SelectInfo, SpecialUse, is_plain_address};
use crate::store::{Flags, MessageMeta};
use crate::{CoreError, Result};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::Path;
use std::time::Duration;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS state (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS folders (
    id       TEXT PRIMARY KEY,
    name     TEXT NOT NULL,
    parent   TEXT,
    -- Where the delta query of its messages goes on.
    link     TEXT
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS items (
    graph_id TEXT PRIMARY KEY,
    folder   TEXT NOT NULL,
    -- The folder it was in before it went to Trash or Spam.
    previous TEXT,
    -- One of `All`, `Junk`, `Trash`.
    box      TEXT NOT NULL,
    -- NULL for a mail that is being sent, and until the first full list.
    uid      INTEGER,
    msgid    INTEGER NOT NULL UNIQUE,
    thrid    INTEGER NOT NULL,
    modseq   INTEGER NOT NULL,
    date     INTEGER NOT NULL,
    mid      TEXT,
    -- The Message-ID we gave a draft, if Exchange gave it another one.
    our_mid  TEXT,
    missing  INTEGER NOT NULL DEFAULT 0,
    json     TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS items_uid ON items(box, uid);
CREATE INDEX IF NOT EXISTS items_thread ON items(thrid);
CREATE INDEX IF NOT EXISTS items_mid ON items(mid);
CREATE INDEX IF NOT EXISTS items_our_mid ON items(our_mid) WHERE our_mid IS NOT NULL;
CREATE INDEX IF NOT EXISTS items_folder ON items(folder);
CREATE INDEX IF NOT EXISTS items_missing ON items(missing) WHERE missing = 1;
-- Mails on their way out. Each is a draft at Microsoft until it is sent.
CREATE TABLE IF NOT EXISTS sends (
    mid        TEXT PRIMARY KEY,
    graph_id   TEXT,
    created_at INTEGER NOT NULL,
    -- When Microsoft was first asked to send it.
    asked_at   INTEGER,
    sent       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS sends_graph ON sends(graph_id);
"#;

/// What we ask Graph to tell about a message.
pub(super) const FIELDS: &str = "id,changeKey,conversationId,receivedDateTime,subject,from,\
toRecipients,ccRecipients,isRead,isDraft,flag,internetMessageId,hasAttachments,parentFolderId";

/// The folders that Graph has a fixed name for and that matter here.
pub(super) const WELL_KNOWN: [&str; 8] = [
    "inbox",
    "drafts",
    "sentitems",
    "deleteditems",
    "junkemail",
    "archive",
    "outbox",
    "syncissues",
];
/// Their content is no mail to show: mail on its way out, and error reports.
const LEFT_OUT: [&str; 2] = ["outbox", "syncissues"];

pub(super) struct Mirror {
    db: Connection,
}

pub(super) struct Item {
    pub graph_id: String,
    pub folder: String,
    pub previous: Option<String>,
    pub uid: Option<u32>,
    pub msgid: u64,
    pub json: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Send {
    pub graph_id: Option<String>,
    pub created_at: i64,
    pub asked_at: Option<i64>,
    pub sent: bool,
}

/// Who a change of a message comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    /// This app: a draft stays the message it was.
    Us,
    Server,
}

fn box_name(b: SpecialUse) -> &'static str {
    match b {
        SpecialUse::All | SpecialUse::Drafts => "All",
        SpecialUse::Junk => "Junk",
        SpecialUse::Trash => "Trash",
    }
}

/// A positive number that stays the same for the same text.
fn number(parts: &[&str]) -> u64 {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    let first: [u8; 8] = h.finalize()[..8].try_into().expect("eight bytes");
    (u64::from_be_bytes(first) & i64::MAX as u64).max(1)
}

fn text<'a>(json: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    json.get(key)?.as_str()
}

fn yes(json: &Map<String, Value>, key: &str) -> bool {
    json.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(super) fn is_draft(json: &Map<String, Value>) -> bool {
    yes(json, "isDraft")
}

pub(super) fn bare_id(id: &str) -> &str {
    id.trim().trim_matches(['<', '>'])
}

fn unix(time: &str) -> Option<i64> {
    mail_parser::DateTime::parse_rfc3339(time).map(|d| d.to_timestamp())
}

/// Name and address of a recipient as Graph writes it.
fn recipient(v: &Value) -> (Option<&str>, Option<&str>) {
    let get = |k: &str| {
        let s = v["emailAddress"][k].as_str()?.trim();
        (!s.is_empty()).then_some(s)
    };
    let address = get("address");
    (get("name").filter(|n| Some(*n) != address), address)
}

fn shown(v: &Value) -> String {
    match recipient(v) {
        (Some(name), Some(address)) => format!("{name} <{address}>"),
        (one, other) => one.or(other).unwrap_or_default().to_owned(),
    }
}

/// The addresses in the lists `keys` of a message, in lower case.
pub(super) fn addresses(json: &Map<String, Value>, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .filter_map(|k| json.get(*k)?.as_array())
        .flatten()
        .filter_map(|r| recipient(r).1.map(str::to_lowercase))
        .collect()
}

fn flags(json: &Map<String, Value>) -> Flags {
    let mut f = Flags::empty();
    f.set(Flags::SEEN, yes(json, "isRead"));
    f.set(Flags::DRAFT, is_draft(json));
    let flag = json.get("flag").and_then(|f| f["flagStatus"].as_str());
    f.set(Flags::FLAGGED, flag == Some("flagged"));
    f
}

/// The folders by id, with what follows from them.
struct Folders {
    /// Id to name and parent.
    all: HashMap<String, (String, Option<String>)>,
    known: HashMap<String, &'static str>,
}

impl Folders {
    fn read(db: &Connection) -> Result<Self> {
        let mut stmt = db.prepare_cached("SELECT id, name, parent FROM folders")?;
        let all = stmt
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        let mut known = HashMap::new();
        for name in WELL_KNOWN {
            if let Some(id) = state(db, &format!("folder:{name}"))? {
                known.insert(id, name);
            }
        }
        Ok(Self { all, known })
    }

    /// The folder and the ones it is in, from the inside out.
    fn path<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        // Not deeper than Exchange allows, should the parents run in a circle.
        std::iter::successors(Some(id), |id| self.all.get(*id)?.1.as_deref()).take(300)
    }

    fn known(&self, id: &str) -> Option<&'static str> {
        self.known.get(id).copied()
    }

    fn left_out(&self, id: &str) -> bool {
        self.path(id)
            .any(|f| self.known(f).is_some_and(|k| LEFT_OUT.contains(&k)))
    }

    fn box_of(&self, id: &str) -> SpecialUse {
        self.path(id)
            .find_map(|f| match self.known(f)? {
                "deleteditems" => Some(SpecialUse::Trash),
                "junkemail" => Some(SpecialUse::Junk),
                _ => None,
            })
            .unwrap_or(SpecialUse::All)
    }

    /// The labels Gmail would show for a message in this folder.
    fn labels(&self, id: &str, json: &Map<String, Value>) -> Vec<String> {
        let mut out = Vec::new();
        if self.box_of(id) == SpecialUse::All {
            match self.known(id) {
                Some("inbox") => out.push("\\Inbox".to_owned()),
                Some("sentitems") if !is_draft(json) => out.push("\\Sent".to_owned()),
                Some(_) => {}
                None => {
                    let mut names: Vec<&str> = self
                        .path(id)
                        .filter_map(|f| self.all.get(f).map(|f| f.0.as_str()))
                        .collect();
                    names.reverse();
                    // A backslash at the start is for the labels above.
                    let name = names.join("/").trim_start_matches('\\').to_owned();
                    if !name.is_empty() {
                        out.push(name);
                    }
                }
            }
            if is_draft(json) {
                out.push("\\Draft".to_owned());
            }
        }
        if flags(json).contains(Flags::FLAGGED) {
            out.push("\\Starred".to_owned());
        }
        out
    }
}

fn state(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT value FROM state WHERE key = ?1")?
        .query_row([key], |r| r.get(0))
        .optional()?)
}

fn set_state(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO state (key, value) VALUES (?1, ?2)")?
        .execute([key, value])?;
    Ok(())
}

fn counter(db: &Connection, key: &str) -> Result<u64> {
    Ok(state(db, key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

fn count_up(db: &Connection, key: &str) -> Result<u64> {
    let n = counter(db, key)? + 1;
    set_state(db, key, &n.to_string())?;
    Ok(n)
}

const COLS: &str = "graph_id, folder, previous, uid, msgid, json";

fn item(r: &Row<'_>) -> rusqlite::Result<Item> {
    let json: String = r.get(5)?;
    Ok(Item {
        graph_id: r.get(0)?,
        folder: r.get(1)?,
        previous: r.get(2)?,
        uid: r.get(3)?,
        msgid: r.get::<_, i64>(4)? as u64,
        json: serde_json::from_str(&json).unwrap_or_default(),
    })
}

impl Mirror {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        if state(&db, "uidvalidity")?.is_none() {
            let mut b = [0u8; 4];
            getrandom::fill(&mut b).expect("the OS random source is available");
            let v = (u32::from_be_bytes(b) >> 1).max(1);
            set_state(&db, "uidvalidity", &v.to_string())?;
        }
        Ok(Self { db })
    }

    fn change<T>(&mut self, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn state(&self, key: &str) -> Result<Option<String>> {
        state(&self.db, key)
    }

    pub fn set_state(&self, key: &str, value: &str) -> Result<()> {
        set_state(&self.db, key, value)
    }

    /// Whether every message was listed once, so that they have numbers.
    pub fn ready(&self) -> Result<bool> {
        Ok(self.state("ready")?.is_some())
    }

    /// Numbers the messages, the oldest first, as the engine expects it.
    pub fn make_ready(&mut self) -> Result<()> {
        self.change(|tx| {
            if state(tx, "ready")?.is_some() {
                return Ok(());
            }
            let rows: Vec<(String, String, String)> = tx
                .prepare("SELECT graph_id, box, json FROM items ORDER BY date, graph_id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, name, json) in rows {
                let json: Map<String, Value> = serde_json::from_str(&json).unwrap_or_default();
                if !being_sent(tx, &id, &json)? {
                    let uid = count_up(tx, &format!("uid:{name}"))?;
                    tx.prepare_cached("UPDATE items SET uid = ?2 WHERE graph_id = ?1")?
                        .execute(params![id, uid as i64])?;
                }
            }
            set_state(tx, "ready", "1")
        })
    }

    /// A number that grows with every change.
    pub fn modseq(&self) -> Result<u64> {
        counter(&self.db, "modseq")
    }

    // ---- Folders ----

    /// Takes over a page of the folder list.
    pub fn put_folders(&mut self, page: &[Value]) -> Result<()> {
        self.change(|tx| {
            for f in page {
                let Some(id) = f["id"].as_str() else { continue };
                if !f["@removed"].is_null() {
                    // Its messages go too, unless they turn up elsewhere.
                    tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
                    tx.execute("UPDATE items SET missing = 1 WHERE folder = ?1", [id])?;
                    continue;
                }
                if f["@odata.type"].as_str() == Some("#microsoft.graph.mailSearchFolder") {
                    continue;
                }
                tx.execute(
                    "INSERT INTO folders (id, name, parent) VALUES (?1, ?2, ?3)
                     ON CONFLICT (id) DO UPDATE SET name = COALESCE(?4, name),
                         parent = COALESCE(?3, parent)",
                    params![
                        id,
                        f["displayName"].as_str().unwrap_or_default(),
                        f["parentFolderId"].as_str(),
                        f["displayName"].as_str(),
                    ],
                )?;
            }
            // A folder that went to Deleted Items took its messages along.
            let folders = Folders::read(tx)?;
            let moved: Vec<String> = tx
                .prepare("SELECT DISTINCT folder, box FROM items")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|(f, b)| folders.all.contains_key(f) && box_name(folders.box_of(f)) != b)
                .map(|(f, _)| f)
                .collect();
            for folder in moved {
                let items: Vec<Item> = tx
                    .prepare(&format!("SELECT {COLS} FROM items WHERE folder = ?1"))?
                    .query_map([&folder], item)?
                    .collect::<rusqlite::Result<_>>()?;
                for i in items {
                    put(tx, &folders, &folder, &i.graph_id, &Map::new(), By::Us)?;
                }
            }
            Ok(())
        })
    }

    /// The folders whose messages count, the most wanted first, with the link
    /// to go on with.
    pub fn folders(&self) -> Result<Vec<(String, Option<String>)>> {
        let folders = Folders::read(&self.db)?;
        let mut out: Vec<(String, Option<String>)> = self
            .db
            .prepare_cached("SELECT id, link FROM folders ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        out.retain(|(id, _)| !folders.left_out(id));
        out.sort_by_key(|(id, _)| {
            let known = folders.known(id);
            let place = |k| WELL_KNOWN.iter().position(|w| *w == k);
            known.and_then(place).unwrap_or(WELL_KNOWN.len())
        });
        Ok(out)
    }

    pub fn well_known(&self, name: &str) -> Result<Option<String>> {
        self.state(&format!("folder:{name}"))
    }

    /// Whether the folder is one whose messages are listed.
    pub fn has_folder(&self, id: &str) -> Result<bool> {
        let folders = Folders::read(&self.db)?;
        Ok(folders.all.contains_key(id) && !folders.left_out(id))
    }

    /// The delta query of a folder starts again. What it does not list again
    /// is gone.
    pub fn restart_folder(&mut self, id: &str) -> Result<()> {
        self.change(|tx| {
            tx.execute("UPDATE folders SET link = NULL WHERE id = ?1", [id])?;
            tx.execute("UPDATE items SET missing = 1 WHERE folder = ?1", [id])?;
            Ok(())
        })
    }

    /// Takes over a page of the messages of `folder`. Returns the ids of new
    /// ones that Graph told too little about.
    pub fn put_page(&mut self, folder: &str, page: &[Value], link: &str) -> Result<Vec<String>> {
        self.change(|tx| {
            let folders = Folders::read(tx)?;
            let mut unclear = Vec::new();
            for m in page {
                let (Some(id), Some(json)) = (m["id"].as_str(), m.as_object()) else {
                    continue;
                };
                if json.contains_key("@removed") {
                    // Deleted, or moved and then listed in the other folder.
                    tx.prepare_cached(
                        "UPDATE items SET missing = 1 WHERE graph_id = ?1 AND folder = ?2",
                    )?
                    .execute([id, folder])?;
                } else if !put(tx, &folders, folder, id, json, By::Server)? {
                    unclear.push(id.to_owned());
                }
            }
            tx.execute("UPDATE folders SET link = ?2 WHERE id = ?1", [folder, link])?;
            Ok(unclear)
        })
    }

    /// Messages that were in no folder when it was last looked.
    pub fn missing(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .prepare_cached("SELECT graph_id FROM items WHERE missing = 1")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Forgets those of `ids` that are still missing.
    pub fn drop_missing(&mut self, ids: &[String]) -> Result<()> {
        self.change(|tx| {
            for id in ids {
                let n = tx
                    .prepare_cached("DELETE FROM items WHERE graph_id = ?1 AND missing = 1")?
                    .execute([id])?;
                if n > 0 {
                    count_up(tx, "modseq")?;
                }
            }
            Ok(())
        })
    }

    pub fn remove(&mut self, graph_id: &str) -> Result<()> {
        self.change(|tx| {
            tx.execute("DELETE FROM items WHERE graph_id = ?1", [graph_id])?;
            count_up(tx, "modseq").map(drop)
        })
    }

    // ---- Messages ----

    /// Takes over one message. `false` if it is new and not told in full.
    pub fn put(&mut self, folder: &str, json: &Value, by: By) -> Result<bool> {
        let (Some(id), Some(json)) = (json["id"].as_str(), json.as_object()) else {
            return Err(CoreError::Imap("Microsoft Graph: no message".into()));
        };
        self.change(|tx| put(tx, &Folders::read(tx)?, folder, id, json, by))
    }

    pub fn set_our_mid(&self, graph_id: &str, mid: &str) -> Result<()> {
        self.db.execute(
            "UPDATE items SET our_mid = ?2 WHERE graph_id = ?1",
            [graph_id, mid],
        )?;
        Ok(())
    }

    pub fn select(&self, b: SpecialUse) -> Result<SelectInfo> {
        let name = box_name(b);
        let exists = self.db.query_row(
            "SELECT COUNT(*) FROM items WHERE box = ?1 AND uid IS NOT NULL",
            [name],
            |r| r.get(0),
        )?;
        Ok(SelectInfo {
            uidvalidity: counter(&self.db, "uidvalidity")? as u32,
            uidnext: counter(&self.db, &format!("uid:{name}"))? as u32 + 1,
            highestmodseq: self.modseq()?,
            exists,
        })
    }

    pub fn by_uid(&self, b: SpecialUse, uid: u32) -> Result<Option<Item>> {
        self.one("box = ?1 AND uid = ?2", params![box_name(b), uid])
    }

    pub fn by_msgid(&self, b: SpecialUse, msgid: u64) -> Result<Option<Item>> {
        self.one(
            "box = ?1 AND msgid = ?2 AND uid IS NOT NULL",
            params![box_name(b), msgid as i64],
        )
    }

    pub fn by_graph_id(&self, id: &str) -> Result<Option<Item>> {
        self.one("graph_id = ?1", [id])
    }

    fn one(&self, filter: &str, args: impl rusqlite::Params) -> Result<Option<Item>> {
        Ok(self
            .db
            .prepare_cached(&format!("SELECT {COLS} FROM items WHERE {filter}"))?
            .query_row(args, item)
            .optional()?)
    }

    /// The sorted numbers of the messages in `b` that match `filter`.
    fn uids(&self, b: SpecialUse, filter: &str, arg: impl rusqlite::ToSql) -> Result<Vec<u32>> {
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT uid FROM items WHERE box = ?1 AND uid IS NOT NULL AND {filter} ORDER BY uid"
            ))?
            .query_map(params![box_name(b), arg], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn all_uids(&self, b: SpecialUse) -> Result<Vec<u32>> {
        self.uids(b, "?2", true)
    }

    pub fn thread_uids(&self, b: SpecialUse, thrid: u64) -> Result<Vec<u32>> {
        self.uids(b, "thrid = ?2", thrid as i64)
    }

    pub fn uids_with_attachments(&self, b: SpecialUse) -> Result<Vec<u32>> {
        self.uids(b, "json ->> 'hasAttachments' = ?2", true)
    }

    /// By a Message-ID without its angle brackets.
    pub fn uids_with_mid(&self, b: SpecialUse, mid: &str) -> Result<Vec<u32>> {
        self.uids(b, "(mid = ?2 OR our_mid = ?2)", mid)
    }

    fn between(&self, b: SpecialUse, uids: RangeInclusive<u32>, since: u64) -> Result<Vec<Found>> {
        let folders = Folders::read(&self.db)?;
        Ok(self
            .db
            .prepare_cached(&format!(
                "SELECT {COLS}, thrid, modseq, date FROM items
                 WHERE box = ?1 AND uid BETWEEN ?2 AND ?3 AND modseq > ?4 ORDER BY uid"
            ))?
            .query_map(
                params![box_name(b), uids.start(), uids.end(), since as i64],
                |r| Ok((item(r)?, r.get(6)?, r.get(7)?, r.get(8)?)),
            )?
            .collect::<rusqlite::Result<Vec<(Item, i64, i64, i64)>>>()?
            .into_iter()
            .filter_map(|(item, thrid, modseq, date)| {
                Some(Found {
                    uid: item.uid?,
                    labels: folders.labels(&item.folder, &item.json),
                    thrid: thrid as u64,
                    modseq: modseq as u64,
                    date,
                    item,
                })
            })
            .collect())
    }

    pub fn metas(&self, b: SpecialUse, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        let rows = self.between(b, uids, 0)?;
        Ok(rows.into_iter().map(Found::meta).collect())
    }

    pub fn changed(
        &self,
        b: SpecialUse,
        since: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        let rows = self.between(b, uids, since)?;
        Ok(rows
            .into_iter()
            .map(|r| FlagUpdate {
                uid: r.uid,
                flags: flags(&r.item.json),
                labels: r.labels,
                modseq: r.modseq,
            })
            .collect())
    }

    // ---- Mail on its way out ----

    pub fn send(&self, mid: &str) -> Result<Option<Send>> {
        Ok(self
            .db
            .query_row(
                "SELECT graph_id, created_at, asked_at, sent FROM sends WHERE mid = ?1",
                [mid],
                |r| {
                    Ok(Send {
                        graph_id: r.get(0)?,
                        created_at: r.get(1)?,
                        asked_at: r.get(2)?,
                        sent: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn save_send(&self, mid: &str, s: &Send) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO sends (mid, graph_id, created_at, asked_at, sent)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![mid, s.graph_id, s.created_at, s.asked_at, s.sent],
        )?;
        Ok(())
    }

    pub fn forget_send(&self, mid: &str) -> Result<()> {
        self.db.execute("DELETE FROM sends WHERE mid = ?1", [mid])?;
        Ok(())
    }

    /// Mail made before `before` that never went out, by Message-ID.
    pub fn abandoned_sends(&self, before: i64) -> Result<Vec<(String, Option<String>)>> {
        Ok(self
            .db
            .prepare_cached("SELECT mid, graph_id FROM sends WHERE sent = 0 AND created_at < ?1")?
            .query_map([before], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

struct Found {
    item: Item,
    uid: u32,
    labels: Vec<String>,
    thrid: u64,
    modseq: u64,
    date: i64,
}

impl Found {
    fn meta(self) -> MessageMeta {
        let json = &self.item.json;
        let list = |key: &str| -> Vec<String> {
            let list = json.get(key).and_then(Value::as_array);
            list.into_iter().flatten().map(shown).collect()
        };
        let from = json.get("from").unwrap_or(&Value::Null);
        let (name, address) = recipient(from);
        let address = address.filter(|a| is_plain_address(a));
        MessageMeta {
            gm_msgid: self.item.msgid,
            gm_thrid: self.thrid,
            uid: self.uid,
            flags: flags(json),
            internal_date: self.date,
            // Graph does not tell it before the mail is downloaded.
            size: 0,
            modseq: self.modseq,
            subject: text(json, "subject").unwrap_or_default().to_owned(),
            from: shown(from),
            from_name: address.and(name).map(str::to_owned),
            from_email: address.map(str::to_owned),
            to: list("toRecipients"),
            cc: list("ccRecipients"),
            message_id: text(json, "internetMessageId").map(|i| bare_id(i).to_owned()),
            in_reply_to: None,
            references: Vec::new(),
            bodystructure: None,
            labels: self.labels,
        }
    }
}

/// Whether this is the draft that a mail on its way out is at Microsoft.
fn being_sent(db: &Connection, graph_id: &str, json: &Map<String, Value>) -> Result<bool> {
    Ok(is_draft(json)
        && db
            .prepare_cached("SELECT 1 FROM sends WHERE graph_id = ?1")?
            .exists([graph_id])?)
}

/// Stores what is told about one message, which can be a part of it. `false`
/// if it is new and too little is told.
///
/// A draft that changed becomes another message, as it does in Gmail: the
/// draft sync finds an edit made elsewhere by that. So does one that was sent.
fn put(
    tx: &Transaction<'_>,
    folders: &Folders,
    folder: &str,
    id: &str,
    told: &Map<String, Value>,
    by: By,
) -> Result<bool> {
    let old = tx
        .prepare_cached(&format!(
            "SELECT {COLS}, box, missing FROM items WHERE graph_id = ?1"
        ))?
        .query_row([id], |r| {
            Ok((item(r)?, r.get::<_, String>(6)?, r.get::<_, bool>(7)?))
        })
        .optional()?;
    let mut json = old.as_ref().map(|o| o.0.json.clone()).unwrap_or_default();
    for (k, v) in told {
        if !k.starts_with('@') && k != "id" && k != "parentFolderId" {
            json.insert(k.clone(), v.clone());
        }
    }
    let (Some(conversation), Some(date)) = (
        text(&json, "conversationId"),
        text(&json, "receivedDateTime").and_then(unix),
    ) else {
        return Ok(false);
    };
    let special = folders.box_of(folder);
    let name = box_name(special);
    let draft = is_draft(&json);
    let key = |j: &Map<String, Value>| text(j, "changeKey").unwrap_or_default().to_owned();
    let msgid = match &old {
        Some((o, _, _)) if draft == is_draft(&o.json) => {
            let edited = draft
                && by == By::Server
                && special == SpecialUse::All
                && key(&json) != key(&o.json);
            (!edited).then_some(o.msgid)
        }
        _ => None,
    };
    let msgid = match msgid {
        Some(same) => same,
        None => {
            let key = if draft { key(&json) } else { String::new() };
            free_number(tx, id, &key)?
        }
    };
    let hidden = being_sent(tx, id, &json)? || state(tx, "ready")?.is_none();
    let kept_uid = old
        .as_ref()
        .filter(|(o, b, _)| o.msgid == msgid && b == name)
        .and_then(|(o, _, _)| o.uid);
    let uid = match kept_uid {
        _ if hidden => None,
        Some(uid) => Some(uid),
        None => Some(count_up(tx, &format!("uid:{name}"))? as u32),
    };
    if let Some((o, _, missing)) = &old
        && o.json == json
        && o.folder == folder
        && o.uid == uid
        && o.msgid == msgid
    {
        if *missing {
            tx.execute("UPDATE items SET missing = 0 WHERE graph_id = ?1", [id])?;
        }
        return Ok(true);
    }
    let previous =
        old.as_ref().and_then(
            |(o, _, _)| match special != SpecialUse::All && o.folder != folder {
                true if folders.box_of(&o.folder) == SpecialUse::All => Some(o.folder.clone()),
                _ => o.previous.clone(),
            },
        );
    let mid = text(&json, "internetMessageId").map(|i| bare_id(i).to_owned());
    tx.prepare_cached(
        "INSERT INTO items (graph_id, folder, previous, box, uid, msgid, thrid, modseq, date, mid, json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (graph_id) DO UPDATE SET folder = ?2, previous = ?3, box = ?4, uid = ?5,
             msgid = ?6, thrid = ?7, modseq = ?8, date = ?9, mid = ?10, json = ?11, missing = 0",
    )?
    .execute(params![
        id,
        folder,
        previous,
        name,
        uid,
        msgid as i64,
        number(&["thread", conversation]) as i64,
        count_up(tx, "modseq")? as i64,
        date,
        mid,
        Value::Object(json).to_string(),
    ])?;
    Ok(true)
}

/// The number of a message, by its id and, for a draft, its version. Two that
/// meet are so unlikely that the second may get another one each time.
fn free_number(tx: &Transaction<'_>, id: &str, version: &str) -> Result<u64> {
    let mut salt = String::new();
    loop {
        let n = number(&["message", id, version, &salt]);
        let taken = tx
            .prepare_cached("SELECT 1 FROM items WHERE msgid = ?1 AND graph_id <> ?2")?
            .exists(params![n as i64, id])?;
        if !taken {
            return Ok(n);
        }
        salt.push('+');
    }
}
