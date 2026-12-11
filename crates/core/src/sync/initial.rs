//! First sync of a folder: headers only, newest first, in UID windows.
//!
//! The cursor (`synced_min_uid`) is saved after every window, so an
//! interrupted sync resumes where it stopped. Messages above the starting
//! `UIDNEXT` and changes made meanwhile are the incremental sync's job: the
//! folder state saved at the start is what it continues from.

use crate::gmail::{ImapOps, SpecialUse};
use crate::store::Store;
use crate::{AccountId, Result};

pub const DEFAULT_WINDOW: u32 = 500;

/// Gmail categories, as used in `X-GM-RAW "category:<c>"`.
const CATEGORIES: [&str; 5] = ["primary", "promotions", "social", "updates", "forums"];

/// Syncs the headers of All Mail, then Spam and Trash.
pub async fn run(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    window: u32,
) -> Result<()> {
    for folder in SpecialUse::SYNCED {
        sync_folder(imap, store, acct, folder, window.max(1)).await?;
    }
    Ok(())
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

    let mut hi = match state.synced_min_uid {
        Some(min) => min.saturating_sub(1),
        None => state.uidnext.saturating_sub(1),
    };
    while hi >= 1 {
        let lo = hi.saturating_sub(window - 1).max(1);
        let metas = imap.fetch_meta(lo..=hi).await?;
        store.upsert_messages(acct, folder_id, &metas)?;
        state.synced_min_uid = Some(lo);
        store.save_folder_state(folder_id, &state)?;
        hi = lo - 1;
    }
    if state.synced_min_uid.is_none() {
        // Empty folder: mark it done.
        state.synced_min_uid = Some(1);
        store.save_folder_state(folder_id, &state)?;
    }
    store.remove_unmapped(acct, folder_id)
}

/// Fills `messages.category` from Gmail's category search.
pub async fn backfill_categories(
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
    Ok(())
}
