//! Downloads every body, newest first, under a daily byte budget so a
//! large mailbox stays under Gmail's bandwidth limit (~2.5 GB/day).

use crate::blobs::BlobStore;
use crate::gmail::{ImapOps, SpecialUse};
use crate::store::{BodyState, Store};
use crate::{AccountId, CoreError, Result};

pub const DEFAULT_DAILY_BYTES: u64 = 2_000_000_000;

const BATCH: u32 = 50;
/// Mails Gmail may refuse in one run before it counts as trouble with Gmail.
const MAX_REFUSED: u32 = 3;
const KV_KEY: &str = "body_budget";

/// Bytes we may still download today. The day's usage is kept in the
/// `kv` table, so restarts do not reset it.
#[derive(Debug, Clone)]
pub struct ByteBudget {
    limit: u64,
    day: i64,
    used: u64,
}

impl ByteBudget {
    pub fn daily(limit_bytes: u64) -> Self {
        ByteBudget {
            limit: limit_bytes,
            day: -1,
            used: 0,
        }
    }

    fn load(&mut self, store: &Store) -> Result<()> {
        let today = super::unix_now() / 86_400;
        self.day = today;
        self.used = store
            .kv_get(KV_KEY)?
            .and_then(|v| {
                let (day, used) = v.split_once(':')?;
                (day.parse::<i64>().ok()? == today).then(|| used.parse().ok())?
            })
            .unwrap_or(0);
        Ok(())
    }

    /// A message bigger than the whole limit may still go first in a day,
    /// or it would never download.
    fn allows(&self, size: u64) -> bool {
        self.used == 0 || self.used.saturating_add(size) <= self.limit
    }

    fn spend(&mut self, store: &mut Store, bytes: u64) -> Result<()> {
        let today = super::unix_now() / 86_400;
        if today != self.day {
            self.day = today;
            self.used = 0;
        }
        self.used = self.used.saturating_add(bytes);
        store.kv_set(KV_KEY, &format!("{}:{}", self.day, self.used))
    }
}

/// Downloads missing bodies of All Mail, then Spam and Trash. Stops when
/// the budget is used up. Returns the number downloaded.
pub async fn run(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    budget: &mut ByteBudget,
) -> Result<u32> {
    let stored = run_slice(imap, store, blobs, acct, budget, u32::MAX, || false).await?;
    Ok(stored.len() as u32)
}

/// Like [`run`], but stops after `max` downloads, or as soon as `stop`
/// returns true, so a caller can check for new mail in between. Returns the
/// `gm_msgid`s downloaded: their list rows now have a snippet.
pub async fn run_slice(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    budget: &mut ByteBudget,
    max: u32,
    stop: impl Fn() -> bool,
) -> Result<Vec<u64>> {
    budget.load(store)?;
    let mut downloaded = Vec::new();
    let mut refused = 0;
    for folder in SpecialUse::SYNCED {
        let id = store.ensure_special_folder(acct, folder.attr())?;
        if store.folder_state(id)?.uidvalidity == 0 {
            continue;
        }
        let mut selected = false;
        loop {
            let batch = store.bodies_to_fetch(id, BATCH)?;
            if batch.is_empty() {
                break;
            }
            if !selected {
                imap.select(folder).await?;
                selected = true;
            }
            for (msgid, uid, size) in batch {
                if downloaded.len() >= max as usize || stop() || !budget.allows(size.into()) {
                    return Ok(downloaded);
                }
                let raw = match imap.fetch_raw(uid).await {
                    Ok(raw) => raw,
                    Err(CoreError::NotFound) => {
                        // Gone since the last sync; the next sync removes the
                        // row. Do not try it again meanwhile.
                        store.set_body_state(acct, msgid, BodyState::Failed)?;
                        continue;
                    }
                    // One mail that Gmail will not give out must not stop
                    // the older ones. Opening it asks for it again. A lost
                    // connection is another error, and ends the run.
                    Err(CoreError::Rejected(_)) if refused < MAX_REFUSED => {
                        refused += 1;
                        tracing::warn!("a body was refused");
                        store.set_body_state(acct, msgid, BodyState::Failed)?;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let hash = blobs.put(&raw)?;
                let parsed = crate::mime::parse(&raw);
                store.store_body(acct, msgid, &hash, raw.len() as u64, &parsed)?;
                budget.spend(store, raw.len() as u64)?;
                downloaded.push(msgid);
            }
        }
    }
    Ok(downloaded)
}
