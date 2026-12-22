//! Fills the sender fields of rows stored before those columns existed.
//!
//! The fields are read from the message headers only, by the same rules as
//! for new mail, never from the stored display string. Rows with a
//! downloaded body are read from their raw blob; for the rest the headers
//! are fetched again, one UID window per step. A row is marked as checked
//! once its headers were read, also when its `From:` names no clear address,
//! so each row is done once.

use super::initial::DEFAULT_WINDOW;
use crate::blobs::BlobStore;
use crate::gmail::{ImapOps, SpecialUse, read_sender};
use crate::store::{Sender, Store};
use crate::{AccountId, Result};

/// Raw blobs read per step.
const BLOB_BATCH: u32 = 200;

/// Where the backfill goes on. Kept in memory: rows that could not be read
/// are passed over, and tried again when a new cursor starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SenderCursor {
    /// Rows up to this id had their raw blob read.
    after_id: i64,
    blobs_done: bool,
    /// Index into [`SpecialUse::SYNCED`].
    folder: usize,
    /// UIDs of `folder` from here up were fetched; `None` at its start.
    below: Option<u32>,
}

/// One batch of raw blobs or, when those are done, one window of headers.
/// Returns the `gm_thrid`s that changed and whether everything is done.
pub async fn step(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    cur: &mut SenderCursor,
) -> Result<(Vec<u64>, bool)> {
    if !cur.blobs_done {
        let rows = store.unchecked_sender_blobs(acct, cur.after_id, BLOB_BATCH)?;
        if let Some((last, _, _)) = rows.last() {
            cur.after_id = *last;
            let found: Vec<(u64, Sender)> = rows
                .iter()
                .filter_map(|(_, msgid, hash)| {
                    // A missing or damaged blob: the header fetch gets it.
                    let raw = blobs.get(hash).ok()?;
                    Some((*msgid, read_sender(&raw)?))
                })
                .collect();
            return Ok((store.fill_senders(acct, &found)?, false));
        }
        cur.blobs_done = true;
    }
    while let Some(&folder) = SpecialUse::SYNCED.get(cur.folder) {
        let id = store.ensure_special_folder(acct, folder.attr())?;
        let range =
            store.unchecked_sender_uids(id, cur.below.unwrap_or(u32::MAX), DEFAULT_WINDOW)?;
        let Some(range) = range else {
            cur.folder += 1;
            cur.below = None;
            continue;
        };
        // Moved on before the fetch, so a window that always fails cannot
        // hold up the rest of the sync.
        cur.below = Some(*range.start());
        let info = imap.select(folder).await?;
        if info.uidvalidity != store.folder_state(id)?.uidvalidity {
            // The next sync pass fetches the whole folder again.
            cur.folder += 1;
            cur.below = None;
            continue;
        }
        let found: Vec<(u64, Sender)> = imap
            .fetch_meta(range)
            .await?
            .into_iter()
            .map(|m| {
                let sender = Sender {
                    name: m.from_name,
                    address: m.from_email,
                    raw: m.from,
                };
                (m.gm_msgid, sender)
            })
            .collect();
        return Ok((store.fill_senders(acct, &found)?, false));
    }
    Ok((Vec::new(), true))
}
