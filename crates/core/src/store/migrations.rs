//! Forward-only schema migrations, tracked in `PRAGMA user_version`.

use crate::Result;
use rusqlite::Connection;
use std::path::Path;

/// Migration `i` takes the schema from version `i` to `i + 1`.
const MIGRATIONS: &[&str] = &[V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12];

pub const LATEST: i64 = MIGRATIONS.len() as i64;

/// S/MIME: the certificates of other people, by address in lower case, and
/// what the user wants for a draft. `by_user`: the user said that it is
/// right; else an authority that the system trusts did.
const V12: &str = r#"
CREATE TABLE smime_certs (
    account_id INTEGER NOT NULL REFERENCES accounts(id),
    email      TEXT NOT NULL,
    der        BLOB NOT NULL,
    by_user    INTEGER NOT NULL,
    PRIMARY KEY (account_id, email, der)
);
ALTER TABLE drafts ADD COLUMN sign INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN encrypt INTEGER NOT NULL DEFAULT 0;
"#;

/// The summary of a mail. It goes with the message. A row of another
/// `version` is out of date and gets replaced.
const V11: &str = r#"
CREATE TABLE summaries (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    version    INTEGER NOT NULL,
    text       TEXT NOT NULL
);
"#;

/// The translation of a mail into one language: the JSON map of
/// `render::Texts`, not a document. It goes with the message. A row of
/// another `source` or `version` is out of date and gets replaced.
const V10: &str = r#"
CREATE TABLE translations (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    target     TEXT NOT NULL,
    source     TEXT NOT NULL,
    version    INTEGER NOT NULL,
    texts      TEXT NOT NULL,
    PRIMARY KEY (message_id, target)
);
"#;

/// Set when Gmail's copy of a draft was sent or deleted there while the
/// draft had edits Gmail did not: sending it could send the mail twice.
const V9: &str = "ALTER TABLE drafts ADD COLUMN removed INTEGER NOT NULL DEFAULT 0;";

/// Draft sync with Gmail. `rev` counts content changes and `synced_rev` is
/// the last one Gmail has, so drafts from before start as not synced.
/// `gm_msgid` (from V1, never used until now) links the row to the Gmail
/// message. `upload_mid` is the Message-ID of an upload in progress.
/// `draft_trash` holds Gmail copies still to be moved to Trash; it outlives
/// the draft. Thread and digest find a copy that Gmail saved again.
const V8: &str = r#"
ALTER TABLE drafts ADD COLUMN rev INTEGER NOT NULL DEFAULT 1;
ALTER TABLE drafts ADD COLUMN synced_rev INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN from_addr TEXT;
ALTER TABLE drafts ADD COLUMN gm_thrid INTEGER;
ALTER TABLE drafts ADD COLUMN remote_digest TEXT;
ALTER TABLE drafts ADD COLUMN upload_mid TEXT;
ALTER TABLE drafts ADD COLUMN upload_rev INTEGER;
ALTER TABLE drafts ADD COLUMN sync_after INTEGER;
ALTER TABLE drafts ADD COLUMN sync_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN sync_error TEXT;
CREATE UNIQUE INDEX drafts_remote ON drafts(account_id, gm_msgid)
    WHERE gm_msgid IS NOT NULL;

CREATE TABLE draft_trash (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts(id),
    gm_msgid        INTEGER,
    message_id      TEXT,
    gm_thrid        INTEGER,
    digest          TEXT,
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, gm_msgid),
    UNIQUE (account_id, message_id),
    CHECK (gm_msgid IS NOT NULL OR message_id IS NOT NULL)
);
"#;

/// Whether the sender fields were read from the headers. Existing rows
/// start unchecked; the sync fills them in (see `sync::senders`). A checked
/// row without `from_email` has no clear address and is not tried again.
const V7: &str = r#"
ALTER TABLE messages ADD COLUMN sender_checked INTEGER NOT NULL DEFAULT 0;
CREATE INDEX messages_sender_unchecked ON messages(folder_id, uid)
    WHERE sender_checked = 0 AND from_email IS NULL;
"#;

/// The sender as separate fields, set only when `From:` clearly names one
/// address. Older rows stay NULL: `from_addr` cannot be split reliably, so
/// they show as that text until their headers are fetched again.
const V5: &str = r#"
ALTER TABLE messages ADD COLUMN from_name TEXT;
ALTER TABLE messages ADD COLUMN from_email TEXT;
"#;

/// The size of each cached remote image, so the cache can be kept under a
/// total. Rows cached before have size 0; they are the oldest, so they go
/// first once the cache is full. The index finds whether an evicted
/// image's blob is still used.
const V4: &str = r#"
ALTER TABLE remote_cache ADD COLUMN size INTEGER NOT NULL DEFAULT 0;
CREATE INDEX remote_cache_blob ON remote_cache(blob);
"#;

/// Op queue: the `ops` table comes from V1; this adds the drain index.
/// `state` is one of `queued`, `running`, `failed`.
const V3: &str = "CREATE INDEX ops_due ON ops(account_id, state, next_attempt_at);";

/// Compose: richer drafts and the persistent outbox. Early compose builds
/// shipped this as version 4; see [`migrate`].
const V6: &str = r#"
ALTER TABLE drafts ADD COLUMN kind TEXT NOT NULL DEFAULT 'new';
ALTER TABLE drafts ADD COLUMN "references" TEXT;
ALTER TABLE drafts ADD COLUMN forward_of INTEGER;
ALTER TABLE drafts ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE drafts ADD COLUMN text TEXT;
ALTER TABLE drafts ADD COLUMN created_at INTEGER;

CREATE TABLE outbox (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts(id),
    draft_id        INTEGER NOT NULL,
    message_id      TEXT NOT NULL,
    raw_blob        TEXT NOT NULL,
    rcpt_json       TEXT NOT NULL,
    state           TEXT NOT NULL,
    send_after      INTEGER NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER,
    last_error      TEXT,
    created_at      INTEGER NOT NULL DEFAULT (unixepoch()),
    sent_at         INTEGER
);
CREATE INDEX outbox_due ON outbox(account_id, state, send_after);
"#;

/// Remote images fetched for allowed mails, by URL.
const V2: &str = r#"
CREATE TABLE remote_cache (
    url        TEXT PRIMARY KEY,
    mime       TEXT NOT NULL,
    blob       TEXT NOT NULL,
    fetched_at INTEGER NOT NULL
);
"#;

const V1: &str = r#"
CREATE TABLE accounts (
    id           INTEGER PRIMARY KEY,
    email        TEXT NOT NULL UNIQUE,
    auth_kind    TEXT NOT NULL DEFAULT 'oauth_google',
    capabilities TEXT,
    created_at   INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE folders (
    id                     INTEGER PRIMARY KEY,
    account_id             INTEGER NOT NULL REFERENCES accounts(id),
    path                   TEXT NOT NULL,
    special_use            TEXT,
    uidvalidity            INTEGER NOT NULL DEFAULT 0,
    uidnext                INTEGER NOT NULL DEFAULT 0,
    highestmodseq          INTEGER NOT NULL DEFAULT 0,
    synced_min_uid         INTEGER,
    last_full_reconcile_at INTEGER,
    UNIQUE (account_id, path)
);

CREATE TABLE messages (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts(id),
    gm_msgid        INTEGER NOT NULL,
    gm_thrid        INTEGER NOT NULL,
    folder_id       INTEGER NOT NULL REFERENCES folders(id),
    uid             INTEGER NOT NULL,
    internal_date   INTEGER NOT NULL,
    size            INTEGER NOT NULL,
    flags           INTEGER NOT NULL,
    modseq          INTEGER NOT NULL,
    message_id_hdr  TEXT,
    in_reply_to     TEXT,
    references_hdr  TEXT,
    subject         TEXT NOT NULL,
    from_addr       TEXT NOT NULL,
    to_json         TEXT NOT NULL,
    cc_json         TEXT NOT NULL,
    snippet         TEXT,
    has_attachments INTEGER NOT NULL DEFAULT 0,
    body_state      TEXT NOT NULL DEFAULT 'none'
                    CHECK (body_state IN ('none', 'fetching', 'ready', 'failed')),
    raw_blob        TEXT,
    bodystructure   TEXT,
    category        TEXT
                    CHECK (category IN ('primary', 'promotions', 'social', 'updates', 'forums')),
    UNIQUE (account_id, gm_msgid)
);
CREATE INDEX messages_thread ON messages(account_id, gm_thrid);
CREATE INDEX messages_folder_uid ON messages(folder_id, uid);
CREATE INDEX messages_body_state ON messages(account_id, body_state, internal_date);

CREATE TABLE labels (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL REFERENCES accounts(id),
    name        TEXT NOT NULL,
    system_kind TEXT,
    color       TEXT,
    UNIQUE (account_id, name)
);

CREATE TABLE message_labels (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    label_id   INTEGER NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, label_id)
) WITHOUT ROWID;
CREATE INDEX message_labels_label ON message_labels(label_id, message_id);

CREATE TABLE threads (
    id            INTEGER NOT NULL,
    account_id    INTEGER NOT NULL REFERENCES accounts(id),
    last_date     INTEGER NOT NULL,
    subject       TEXT NOT NULL,
    participants  TEXT NOT NULL,
    unread_count  INTEGER NOT NULL,
    message_count INTEGER NOT NULL,
    label_mask    INTEGER NOT NULL,
    PRIMARY KEY (account_id, id)
);
CREATE INDEX threads_by_date ON threads(account_id, last_date DESC, id DESC);

CREATE TABLE parts (
    message_id  INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    idx         INTEGER NOT NULL,
    mime        TEXT NOT NULL,
    filename    TEXT,
    size        INTEGER NOT NULL,
    content_id  TEXT,
    disposition TEXT,
    blob        TEXT,
    PRIMARY KEY (message_id, idx)
);

CREATE TABLE blobs (
    hash     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    refcount INTEGER NOT NULL
);

CREATE TABLE ops (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts(id),
    kind            TEXT NOT NULL,
    payload         TEXT NOT NULL,
    state           TEXT NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER,
    last_error      TEXT,
    created_at      INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE drafts (
    id           INTEGER PRIMARY KEY,
    account_id   INTEGER NOT NULL REFERENCES accounts(id),
    gm_msgid     INTEGER,
    in_reply_to  TEXT,
    subject      TEXT,
    html         TEXT,
    to_json      TEXT,
    cc_json      TEXT,
    bcc_json     TEXT,
    updated_at   INTEGER NOT NULL,
    server_state TEXT
);

-- Contentless: the indexed text is Turkish-normalised, so it is not a copy
-- of any stored column. rowid = messages.id.
CREATE VIRTUAL TABLE messages_fts USING fts5(
    subject, from_addr, to_addrs, body_text,
    content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE remote_content_allow (
    account_id       INTEGER NOT NULL REFERENCES accounts(id),
    sender_or_domain TEXT NOT NULL,
    PRIMARY KEY (account_id, sender_or_domain)
);

CREATE TABLE kv (
    key   TEXT PRIMARY KEY,
    value TEXT
);
"#;

const HAS_V4: &str = "SELECT 1 FROM pragma_table_info('remote_cache') WHERE name = 'size'";
const HAS_V6: &str = "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'outbox'";

fn exists(conn: &Connection, sql: &str) -> Result<bool> {
    Ok(conn.prepare(sql)?.exists([])?)
}

/// Brings the schema up to [`LATEST`]. Before the first pending migration it
/// writes a consistent copy of the database to `<path>.bak`.
///
/// Early compose builds used version 4 for what is now [`V6`]. Such a
/// database has the outbox but not the [`V4`] column, so it gets V4 here and
/// skips V6 below. Both checks look at the schema, so a retry after a
/// partial run is safe.
pub fn migrate(conn: &mut Connection, path: &Path) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current >= LATEST {
        return Ok(());
    }
    let mut bak = path.as_os_str().to_owned();
    bak.push(".bak");
    match std::fs::remove_file(&bak) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let bak = bak
        .to_str()
        .ok_or_else(|| crate::CoreError::Parse("database path is not valid UTF-8".into()))?;
    conn.execute("VACUUM INTO ?1", [bak])?;

    if current >= 4 && !exists(conn, HAS_V4)? {
        let tx = super::write_tx(conn)?;
        tx.execute_batch(V4)?;
        tx.commit()?;
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = super::write_tx(conn)?;
        if i != 5 || !exists(&tx, HAS_V6)? {
            tx.execute_batch(sql)?;
        }
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Migrates a database made of `steps` at `version`, with one draft in
    /// it, and returns its schema and version.
    fn upgraded(steps: &[&str], version: i64) -> (Vec<String>, i64) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        let mut conn = Connection::open(&path).unwrap();
        for sql in steps {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", version).unwrap();
        if version > 0 {
            conn.execute_batch(
                "INSERT INTO accounts(id, email) VALUES (1, 'user@example.com');
                 INSERT INTO drafts(account_id, subject, updated_at) VALUES (1, 'kept', 5);",
            )
            .unwrap();
        }
        migrate(&mut conn, &path).unwrap();
        migrate(&mut conn, &path).unwrap();
        if version > 0 {
            let subject: String = conn
                .query_row("SELECT subject FROM drafts", [], |r| r.get(0))
                .unwrap();
            assert_eq!(subject, "kept");
            let revs: (i64, i64) = conn
                .query_row("SELECT rev, synced_rev FROM drafts", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(revs, (1, 0), "an old draft is still to be uploaded");
        }
        let schema = conn
            .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type, name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let version = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        (schema, version)
    }

    #[test]
    fn every_known_database_reaches_the_same_schema() {
        let fresh = upgraded(&[], 0);
        assert_eq!(fresh.1, LATEST);
        assert_eq!(upgraded(&[V1, V2, V3], 3), fresh, "before both");
        assert_eq!(upgraded(&[V1, V2, V3, V4], 4), fresh, "main at 4");
        assert_eq!(upgraded(&[V1, V2, V3, V4, V5], 5), fresh, "main at 5");
        assert_eq!(upgraded(&[V1, V2, V3, V4, V5, V6], 6), fresh, "main at 6");
        assert_eq!(
            upgraded(&[V1, V2, V3, V4, V5, V6, V7], 7),
            fresh,
            "main at 7"
        );
        assert_eq!(
            upgraded(&[V1, V2, V3, V4, V5, V6, V7, V8], 8),
            fresh,
            "main at 8"
        );
        assert_eq!(
            upgraded(&[V1, V2, V3, V4, V5, V6, V7, V8, V9], 9),
            fresh,
            "main at 9"
        );
        assert_eq!(
            upgraded(&[V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11], 11),
            fresh,
            "main at 11"
        );
        assert_eq!(upgraded(&[V1, V2, V3, V6], 4), fresh, "early compose");
        assert_eq!(
            upgraded(&[V1, V2, V3, V6, V5], 5),
            fresh,
            "early compose opened by main"
        );
        assert_eq!(
            upgraded(&[V1, V2, V3, V6, V4], 4),
            fresh,
            "early compose, repair interrupted"
        );
    }
}
