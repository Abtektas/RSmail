//! Keeping a synced folder current.
//!
//! `shallow` is cheap and runs every few minutes: new UIDs above the stored
//! `UIDNEXT`, flag and label changes via `CHANGEDSINCE`, and expunges, found
//! by a UID diff only when the message count disagrees (Gmail has no
//! QRESYNC). `deep` runs daily, at startup and on wake: it compares every
//! UID and every flag, so it also catches what MODSEQ missed.

use super::initial::{self, DEFAULT_WINDOW};
use crate::gmail::{ImapOps, SpecialUse};
use crate::store::{FolderState, Store};
use crate::{AccountId, FolderId, Result};

/// Largest UID range per `CHANGEDSINCE` fetch.
const CHANGED_CHUNK: u32 = 10_000;
/// Largest UID range per full flag fetch of the deep reconcile. Every
/// message in it is answered (10k dense UIDs took up to 7.5 s on a real
/// mailbox), and new mail waits for the step in progress.
const DEEP_CHUNK: u32 = 2_500;

/// What a sync pass changed, as `gm_msgid`s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub new: Vec<u64>,
    pub changed: Vec<u64>,
    pub removed: Vec<u64>,
    /// `gm_thrid`s whose summary changed (for list refreshes).
    pub threads: Vec<u64>,
}

impl SyncReport {
    pub fn is_empty(&self) -> bool {
        self.new.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }

    fn merge(&mut self, other: SyncReport) {
        self.new.extend(other.new);
        self.changed.extend(other.changed);
        self.removed.extend(other.removed);
        self.threads.extend(other.threads);
    }

    fn absorb_removed(&mut self, removed: Vec<(u64, u64)>) {
        for (msgid, thrid) in removed {
            self.removed.push(msgid);
            self.threads.push(thrid);
        }
    }

    /// Adds the threads of new and changed messages; sorts and dedups.
    fn finish(mut self, store: &Store, acct: AccountId) -> Result<SyncReport> {
        let touched: Vec<u64> = self.new.iter().chain(&self.changed).copied().collect();
        self.threads.extend(store.thread_ids(acct, &touched)?);
        self.threads.sort_unstable();
        self.threads.dedup();
        self.changed.sort_unstable();
        self.changed.dedup();
        Ok(self)
    }
}

pub async fn shallow(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    // Expunges are resolved after every folder has picked up its new UIDs:
    // a message moved from All Mail to Trash then already lives in Trash
    // and is not deleted.
    let mut recount = Vec::new();
    for folder in SpecialUse::SYNCED {
        let info = imap.select(folder).await?;
        let id = store.ensure_special_folder(acct, folder.attr())?;
        let mut st = store.folder_state(id)?;
        if st.uidvalidity == 0 {
            continue; // initial sync has not started for this folder
        }
        if st.uidvalidity != info.uidvalidity {
            report.absorb_removed(
                initial::sync_folder(imap, store, acct, folder, DEFAULT_WINDOW).await?,
            );
            continue;
        }
        let first_new = st.uidnext;
        let known_top = first_new.saturating_sub(1);

        report
            .new
            .extend(fetch_new_uids(imap, store, acct, id, &mut st, info.uidnext).await?);

        if info.highestmodseq > st.highestmodseq {
            report
                .changed
                .extend(apply_changes(imap, store, acct, id, st.highestmodseq, known_top).await?);
            st.highestmodseq = info.highestmodseq;
            store.save_folder_state(id, &st)?;
        }
        if folder == SpecialUse::All {
            report.changed.extend(
                initial::categorise_new(imap, store, id, first_new)
                    .await
                    .unwrap_or_default(),
            );
        }

        // Until the initial sync is done the counts differ anyway.
        if st.synced_min_uid == Some(1) && store.folder_count(id)? != info.exists {
            recount.push((folder, id));
        }
    }
    for (folder, id) in recount {
        imap.select(folder).await?;
        report.absorb_removed(remove_missing(imap, store, acct, id).await?);
    }
    report.merge(resolve_unmapped(imap, store, acct).await?);
    report.finish(store, acct)
}

/// New mail in All Mail only: the cheap first part of [`shallow`], so a
/// caller can publish it before the rest of the pass (on a large mailbox
/// the `CHANGEDSINCE` chunks take seconds). [`shallow`] then finds
/// nothing new there. The messages have their category, if Gmail knows it.
pub async fn new_mail(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let id = store.ensure_special_folder(acct, SpecialUse::All.attr())?;
    let mut st = store.folder_state(id)?;
    if st.uidvalidity == 0 {
        return Ok(report);
    }
    let info = imap.select(SpecialUse::All).await?;
    if st.uidvalidity != info.uidvalidity {
        return Ok(report); // `shallow` re-syncs the folder
    }
    let first_new = st.uidnext;
    report.new = fetch_new_uids(imap, store, acct, id, &mut st, info.uidnext).await?;
    if !report.new.is_empty() {
        // `uidnext` is saved: an error now would keep this mail from ever
        // being announced.
        let _ = initial::categorise_new(imap, store, id, first_new).await;
    }
    report.finish(store, acct)
}

/// Fetches the headers of UIDs from the stored `uidnext` up to `uidnext`
/// of the selected folder and saves the new `uidnext`.
async fn fetch_new_uids(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    id: FolderId,
    st: &mut FolderState,
    uidnext: u32,
) -> Result<Vec<u64>> {
    let mut new = Vec::new();
    if uidnext <= st.uidnext {
        return Ok(new);
    }
    let mut lo = st.uidnext.max(1);
    while lo < uidnext {
        let hi = lo.saturating_add(DEFAULT_WINDOW - 1).min(uidnext - 1);
        let metas = imap.fetch_meta(lo..=hi).await?;
        new.extend(store.upsert_messages(acct, id, &metas)?);
        lo = hi + 1;
    }
    st.uidnext = uidnext;
    store.save_folder_state(id, st)?;
    Ok(new)
}

pub async fn deep(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<SyncReport> {
    let mut report = shallow(imap, store, acct).await?;
    report.merge(reconcile(imap, store, acct).await?);
    report.finish(store, acct)
}

/// The part of [`deep`] after [`shallow`]: every UID and every flag.
pub async fn reconcile(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<SyncReport> {
    let mut cur = ReconcileCursor::default();
    let (report, _) = reconcile_until(imap, store, acct, &mut cur, || false).await?;
    Ok(report)
}

/// Where an unfinished deep reconcile goes on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileCursor {
    /// Index into [`SpecialUse::SYNCED`].
    folder: usize,
    /// The UID diff of `folder` is done.
    removed: bool,
    /// Next UID whose flags and labels are compared.
    lo: u32,
    /// UIDVALIDITY of `folder` when its step started: `removed` and `lo`
    /// mean nothing under another one.
    uidvalidity: u32,
}

/// Deep reconcile from `cur`. Between steps (a folder's UID diff, a chunk
/// of flags) it stops when `stop` says so, after at least one step, and
/// returns `false`: `cur` then says where to go on. Returns `true` when
/// every folder is done.
pub async fn reconcile_until(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    cur: &mut ReconcileCursor,
    stop: impl Fn() -> bool,
) -> Result<(SyncReport, bool)> {
    let mut report = SyncReport::default();
    let mut progressed = false;
    let folders = SpecialUse::SYNCED;
    while let Some(&folder) = folders.get(cur.folder) {
        let id = store.ensure_special_folder(acct, folder.attr())?;
        let mut st = store.folder_state(id)?;
        if st.uidvalidity == 0 {
            *cur = ReconcileCursor {
                folder: cur.folder + 1,
                ..Default::default()
            };
            continue;
        }
        if progressed && stop() {
            return Ok((report.finish(store, acct)?, false));
        }
        if cur.uidvalidity != st.uidvalidity {
            // New folder, or Gmail renumbered it since the stop: start over.
            *cur = ReconcileCursor {
                folder: cur.folder,
                uidvalidity: st.uidvalidity,
                ..Default::default()
            };
        }
        imap.select(folder).await?;
        if !cur.removed {
            report.absorb_removed(remove_missing(imap, store, acct, id).await?);
            cur.removed = true;
            cur.lo = 1;
            progressed = true;
        }
        let top = st.uidnext.saturating_sub(1);
        while cur.lo <= top {
            if progressed && stop() {
                return Ok((report.finish(store, acct)?, false));
            }
            let hi = cur.lo.saturating_add(DEEP_CHUNK - 1).min(top);
            let updates = imap.fetch_changed(0, cur.lo..=hi).await?;
            report
                .changed
                .extend(store.apply_flag_updates(acct, id, &updates)?);
            cur.lo = hi + 1;
            progressed = true;
        }
        st.last_full_reconcile_at = Some(super::unix_now());
        store.save_folder_state(id, &st)?;
        *cur = ReconcileCursor {
            folder: cur.folder + 1,
            ..Default::default()
        };
    }
    initial::backfill_from_search(imap, store, acct).await?;
    *cur = ReconcileCursor::default();
    Ok((report.finish(store, acct)?, true))
}

/// Fetches flags and labels changed since `since` for UIDs `1..=top`, in
/// chunks, and stores the ones that differ.
async fn apply_changes(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    id: FolderId,
    since: u64,
    top: u32,
) -> Result<Vec<u64>> {
    let mut changed = Vec::new();
    let mut lo = 1;
    while lo <= top {
        let hi = lo.saturating_add(CHANGED_CHUNK - 1).min(top);
        let updates = imap.fetch_changed(since, lo..=hi).await?;
        changed.extend(store.apply_flag_updates(acct, id, &updates)?);
        lo = hi + 1;
    }
    Ok(changed)
}

/// Deletes local rows whose UID the server no longer has. Rows at UID 0
/// have no UID to compare: [`resolve_unmapped`] deals with them.
async fn remove_missing(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    id: FolderId,
) -> Result<Vec<(u64, u64)>> {
    let remote = imap.search_all_uids().await?; // sorted
    let gone: Vec<u32> = store
        .folder_uids(id)?
        .into_iter()
        .filter(|uid| *uid != 0 && remote.binary_search(uid).is_err())
        .collect();
    store.remove_uids(acct, id, &gone)
}

/// Finds rows left at UID 0 with no pending op (see
/// [`Store::unmapped_rows`]) by `X-GM-MSGID` in the synced folders and
/// stores them where Gmail has them now, with their real UID. A row Gmail
/// has in no synced folder is removed.
async fn resolve_unmapped(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    let mut left: Vec<u64> = store
        .unmapped_rows(acct)?
        .into_iter()
        .map(|(msgid, _)| msgid)
        .collect();
    if left.is_empty() {
        return Ok(report);
    }
    // A message is in exactly one of the synced folders.
    for folder in SpecialUse::SYNCED {
        if left.is_empty() {
            break;
        }
        let id = store.ensure_special_folder(acct, folder.attr())?;
        if store.folder_state(id)?.uidvalidity == 0 {
            continue;
        }
        imap.select(folder).await?;
        let mut still = Vec::new();
        for msgid in left {
            let Some(uid) = imap.search_msgid(msgid).await? else {
                still.push(msgid);
                continue;
            };
            let metas: Vec<_> = imap
                .fetch_meta(uid..=uid)
                .await?
                .into_iter()
                .filter(|m| m.gm_msgid == msgid)
                .collect();
            if metas.is_empty() {
                still.push(msgid);
                continue;
            }
            store.upsert_messages(acct, id, &metas)?;
            report.changed.push(msgid);
        }
        left = still;
    }
    report.absorb_removed(store.remove_unmapped_msgids(acct, &left)?);
    Ok(report)
}
