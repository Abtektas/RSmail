//! First sync of a folder: headers only, newest first, in UID windows.
//!
//! The cursor (`synced_min_uid`) is saved after every window, so an
//! interrupted sync resumes where it stopped. Messages above the starting
//! `UIDNEXT` and changes made meanwhile are the incremental sync's job: the
//! folder state saved at the start is what it continues from.

use crate::gmail::{ImapOps, SpecialUse};
use crate::store::Store;
use crate::{AccountId, FolderId, Result};

pub const DEFAULT_WINDOW: u32 = 500;

/// Gmail categories, as used in `X-GM-RAW "category:<c>"`.
const CATEGORIES: [&str; 5] = ["primary", "promotions", "social", "updates", "forums"];

/// How long after its arrival an Inbox message without a category is looked
/// up again in every pass; after that the daily deep reconcile does it.
const CATEGORY_RETRY_SECS: i64 = 10 * 60;

/// Syncs the headers of All Mail, then Spam and Trash.
pub async fn run(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    window: u32,
) -> Result<()> {
    while !step(imap, store, acct, window).await? {}
    Ok(())
}

/// Fetches one window of headers for the first folder not yet done, so
/// a caller can check for new mail between windows. Returns whether every
/// folder is done.
pub async fn step(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    window: u32,
) -> Result<bool> {
    for folder in SpecialUse::SYNCED {
        let id = store.ensure_special_folder(acct, folder.attr())?;
        if store.folder_state(id)?.synced_min_uid != Some(1) {
            sync_window(imap, store, acct, folder, window.max(1)).await?;
            let synced = SpecialUse::SYNCED.map(SpecialUse::attr);
            return store.initial_sync_done(acct, &synced);
        }
    }
    Ok(true)
}

/// Syncs one folder; returns `(gm_msgid, gm_thrid)` of rows removed after
/// a UIDVALIDITY change (rows the re-fetch did not find again).
pub(crate) async fn sync_folder(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    folder: SpecialUse,
    window: u32,
) -> Result<Vec<(u64, u64)>> {
    loop {
        if let Some(removed) = sync_window(imap, store, acct, folder, window).await? {
            return Ok(removed);
        }
    }
}

/// Fetches the next window of one folder, newest first. When the folder
/// is done, returns the rows removed (see [`sync_folder`]).
async fn sync_window(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    folder: SpecialUse,
    window: u32,
) -> Result<Option<Vec<(u64, u64)>>> {
    let info = imap.select(folder).await?;
    let folder_id = store.ensure_special_folder(acct, folder.attr())?;
    let mut state = store.folder_state(folder_id)?;

    if state.uidvalidity != info.uidvalidity {
        // New folder, or UIDs were reassigned: start over. Rows are keyed by
        // X-GM-MSGID, so re-fetching remaps their UIDs in place and keeps
        // bodies; rows left at UID 0 afterwards are gone from the server.
        if state.uidvalidity != 0 {
            store.reset_uids(folder_id)?;
        }
        state.synced_min_uid = None;
    }
    if state.synced_min_uid.is_none() {
        state.uidvalidity = info.uidvalidity;
        state.uidnext = info.uidnext;
        state.highestmodseq = info.highestmodseq;
        store.save_folder_state(folder_id, &state)?;
    }

    let hi = match state.synced_min_uid {
        Some(min) => min.saturating_sub(1),
        None => state.uidnext.saturating_sub(1),
    };
    if hi >= 1 {
        let lo = hi.saturating_sub(window - 1).max(1);
        let metas = imap.fetch_meta(lo..=hi).await?;
        store.upsert_messages(acct, folder_id, &metas)?;
        state.synced_min_uid = Some(lo);
    } else {
        // Empty folder, or the last window is done: mark it done.
        state.synced_min_uid = Some(1);
    }
    store.save_folder_state(folder_id, &state)?;
    if state.synced_min_uid != Some(1) {
        return Ok(None);
    }
    store.remove_unmapped(acct, folder_id).map(Some)
}

/// Asks Gmail for the category of Inbox messages that have none: those at
/// `from_uid` or above, and recent ones, which its search may not have
/// known yet when they came. All Mail must be selected. Returns the
/// `gm_msgid`s that got a category.
///
/// A failed search is not an error: the messages are stored, and must be
/// announced even without a category (they then count as Primary). If the
/// connection is gone, the caller's next command says so.
pub(crate) async fn categorise_new(
    imap: &mut impl ImapOps,
    store: &mut Store,
    folder: FolderId,
    from_uid: u32,
) -> Result<Vec<u64>> {
    let since = super::unix_now() - CATEGORY_RETRY_SECS;
    let mut left = store.uncategorised_inbox(folder, from_uid, since)?;
    let mut found = Vec::new();
    for c in CATEGORIES {
        let (Some(&(lo, _)), Some(&(hi, _))) = (left.first(), left.last()) else {
            break;
        };
        let uids = match imap.search_raw_in(lo..=hi, &format!("category:{c}")).await {
            Ok(uids) => uids,
            Err(e) => {
                tracing::warn!(class = e.class(), "category search failed");
                break;
            }
        };
        let (hits, rest): (Vec<_>, Vec<_>) =
            left.into_iter().partition(|(uid, _)| uids.contains(uid));
        left = rest;
        let uids: Vec<u32> = hits.iter().map(|(uid, _)| *uid).collect();
        store.set_category_for_uids(folder, &uids, c)?;
        found.extend(hits.into_iter().map(|(_, msgid)| msgid));
    }
    Ok(found)
}

/// Fills `messages.category` from Gmail's category search, and the
/// attachment marker of messages whose body is not downloaded yet.
pub async fn backfill_from_search(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<()> {
    imap.select(SpecialUse::All).await?;
    let folder_id = store.ensure_special_folder(acct, SpecialUse::All.attr())?;
    for c in CATEGORIES {
        let uids = imap.search_raw(&format!("category:{c}")).await?;
        store.set_category_for_uids(folder_id, &uids, c)?;
    }
    // Until a body is downloaded only Gmail knows about its attachments.
    let uids = imap.search_raw("has:attachment").await?;
    store.mark_attachments_for_uids(folder_id, &uids)?;
    Ok(())
}
