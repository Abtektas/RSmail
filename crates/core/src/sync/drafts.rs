//! Keeps local drafts and Gmail's Drafts the same.
//!
//! Gmail cannot change a message, so each revision of a draft is a message
//! of its own (spike S9): Roligmail appends the new one and moves the old one
//! to Trash, and an edit in Gmail shows up as a new message in the same
//! thread. Nothing here deletes text for good: a crash or an unclear answer
//! leaves two copies, never none.

use super::unix_now;
use crate::blobs::BlobStore;
use crate::compose::import::{digest, import};
use crate::compose::mime::{MAX_APPEND_BYTES, build_draft};
use crate::compose::{Draft, DraftId};
use crate::gmail::{ImapOps, SpecialUse};
use crate::store::{DraftMessage, LinkedDraft, MessageMeta, PendingUpload, RemoteDraft, Store};
use crate::{AccountId, CoreError, Result};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::time::sleep;

const DRAFT_LABEL: &str = "\\Draft";
/// How often and how long an appended draft is looked for (it took up to
/// 1.8 s in spike S9).
const FIND_TRIES: u32 = 20;
const FIND_EVERY: Duration = Duration::from_millis(500);
/// Drafts read from Gmail in one call of [`pull`], so new mail does not
/// wait for a long list.
const PULL_BATCH: usize = 20;

/// Seconds to wait after `attempts` failed attempts.
fn backoff(attempts: u32) -> i64 {
    match attempts {
        0 => 30,
        1 => 60,
        2 => 300,
        _ => 900,
    }
}

// ---- Uploads ----

/// Settles uploads that were cut off: links the ones Gmail has, and frees
/// the others to go again.
pub async fn recover(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    me: &str,
) -> Result<bool> {
    let pending = store.pending_uploads(acct)?;
    for up in &pending {
        settle(imap, store, blobs, acct, up, me).await?;
    }
    Ok(!pending.is_empty())
}

async fn settle(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    up: &PendingUpload,
    me: &str,
) -> Result<()> {
    let remote = match find_appended(imap, &up.message_id).await? {
        Some(m) => {
            let raw = imap.fetch_raw(m.uid).await?;
            Some(remote_draft(&m, import(&raw, blobs, me)?.as_ref()))
        }
        None => None,
    };
    match remote {
        Some(remote) => store.finish_upload(acct, up, &remote),
        None => {
            let next = unix_now() + backoff(store.upload_attempts(up.id)?);
            store.give_up_upload(up, next)
        }
    }
}

/// Uploads every due draft. Returns whether any changed state.
pub async fn push(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    me: &str,
    now: i64,
) -> Result<bool> {
    let due = store.due_uploads(acct, now)?;
    if due.is_empty() {
        return Ok(false);
    }
    let from = store.sender_address(acct, me)?;
    for id in &due {
        let Some(draft) = store.get_draft(acct, *id)? else {
            continue;
        };
        let built = match build_draft(&draft, &from, blobs, now) {
            Ok(b) if b.raw.len() <= MAX_APPEND_BYTES => b,
            Ok(_) => {
                store.refuse_upload(*id, draft.rev, "too large for a draft on the mail server")?;
                tracing::warn!(draft = id.0, class = "too_large", "draft not uploaded");
                continue;
            }
            // A lost file, for example. It must not stop the sync pass.
            Err(e) => {
                store.refuse_upload(*id, draft.rev, &e.to_string())?;
                tracing::warn!(draft = id.0, class = e.class(), "draft not uploaded");
                continue;
            }
        };
        let up = PendingUpload {
            id: *id,
            message_id: built.message_id.trim_matches(['<', '>']).to_owned(),
        };
        if !store.start_upload(*id, draft.rev, &up.message_id)? {
            continue;
        }
        match imap.append_draft(&built.raw).await {
            Ok(()) => settle(imap, store, blobs, acct, &up, me).await?,
            Err(CoreError::Rejected(reason)) => {
                store.fail_upload(&up, Some(&reason), None)?;
                tracing::warn!(draft = id.0, class = "rejected", "draft not uploaded");
            }
            Err(CoreError::Throttled) => {
                let next = now + backoff(store.upload_attempts(*id)?);
                store.fail_upload(&up, None, Some(next))?;
                tracing::warn!(draft = id.0, class = "throttled", "draft not uploaded");
            }
            // It may be in Gmail: `recover` finds out on the next connection.
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// The appended draft with this Message-ID in All Mail, which is left
/// selected.
async fn find_appended(imap: &mut impl ImapOps, message_id: &str) -> Result<Option<MessageMeta>> {
    for n in 0..FIND_TRIES {
        if n > 0 {
            sleep(FIND_EVERY).await;
        }
        imap.select(SpecialUse::All).await?;
        if let Some(uid) = imap.search_message_id(message_id).await?.last() {
            let found = imap.fetch_meta(*uid..=*uid).await?.into_iter().next();
            if found.is_some() {
                return Ok(found);
            }
        }
    }
    Ok(None)
}

/// An unreadable copy has the empty digest, which equals no other.
fn remote_draft(m: &MessageMeta, content: Option<&Draft>) -> RemoteDraft {
    RemoteDraft {
        gm_msgid: m.gm_msgid,
        gm_thrid: m.gm_thrid,
        digest: content.map(digest).unwrap_or_default(),
    }
}

// ---- Changes made in Gmail ----

/// What [`pull`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pulled {
    pub changed: bool,
    /// Not everything was read; call again.
    pub more: bool,
}

/// Takes over drafts written, changed or removed in Gmail. Call it after a
/// sync of All Mail: it starts from the local message list.
pub async fn pull(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    me: &str,
    now: i64,
) -> Result<Pulled> {
    let mut out = Pulled::default();
    let linked = store.linked_drafts(acct)?;
    let messages = store.draft_messages(acct)?;
    let present: HashSet<u64> = messages.iter().map(|m| m.gm_msgid).collect();
    let known: HashSet<u64> = linked.iter().map(|l| l.remote.gm_msgid).collect();
    let mut fresh: Vec<DraftMessage> = messages
        .into_iter()
        .filter(|m| !known.contains(&m.gm_msgid))
        .collect();

    let mut gone: Vec<LinkedDraft> = Vec::new();
    for l in linked {
        if l.in_outbox {
            // `may_send` decides about this draft and its thread.
            fresh.retain(|m| m.gm_thrid != l.remote.gm_thrid);
        } else if !present.contains(&l.remote.gm_msgid)
            // The local list can be behind: only Gmail's answer counts.
            && find_draft(imap, l.remote.gm_msgid).await?.is_none()
        {
            gone.push(l);
        }
    }

    let mut lost_in: HashMap<u64, usize> = HashMap::new();
    for l in &gone {
        *lost_in.entry(l.remote.gm_thrid).or_default() += 1;
    }
    for l in gone {
        let thrid = l.remote.gm_thrid;
        let candidates: Vec<usize> = (0..fresh.len())
            .filter(|i| fresh[*i].gm_thrid == thrid)
            .collect();
        let successor = match candidates[..] {
            [i] if lost_in[&thrid] == 1 => Some(fresh.remove(i)),
            _ => None,
        };
        match successor {
            None => store.drop_remote_draft(l.id, now)?,
            Some(m) => {
                let Some(draft) = read(imap, store, blobs, acct, &m, me).await? else {
                    // Gmail has a newer version we cannot read. Leave the
                    // local one as it is.
                    continue;
                };
                let remote = RemoteDraft {
                    gm_msgid: m.gm_msgid,
                    gm_thrid: m.gm_thrid,
                    digest: digest(&draft),
                };
                if remote.digest == l.remote.digest {
                    store.relink_draft(l.id, &remote)?;
                } else {
                    store.take_remote_edit(acct, l.id, &draft, &remote, now)?;
                }
            }
        }
        out.changed = true;
    }

    let mut read_now = 0;
    for m in fresh {
        if read_now == PULL_BATCH {
            out.more = true;
            break;
        }
        if m.raw.is_none() {
            read_now += 1;
        }
        let Some(draft) = read(imap, store, blobs, acct, &m, me).await? else {
            continue;
        };
        let remote = RemoteDraft {
            gm_msgid: m.gm_msgid,
            gm_thrid: m.gm_thrid,
            digest: digest(&draft),
        };
        // A draft that was discarded, sent or replaced here, and that Gmail
        // had only saved again before its copy was removed.
        if let Some(due) = store.find_replaced_trash(acct, &remote)?
            && let Some(old) = due.gm_msgid
            && find_draft(imap, old).await?.is_none()
        {
            store.retarget_draft_trash(due.row, m.gm_msgid)?;
            continue;
        }
        store.import_draft(acct, &draft, &remote)?;
        out.changed = true;
    }
    Ok(out)
}

/// The content of a draft message, downloaded if it is not cached. `None`
/// if it is gone or cannot be read.
async fn read(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    m: &DraftMessage,
    me: &str,
) -> Result<Option<Draft>> {
    let cached = m.raw.as_ref().and_then(|h| blobs.get(h).ok());
    let raw = match cached {
        Some(raw) => raw,
        None => {
            imap.select(SpecialUse::All).await?;
            let raw = match imap.fetch_raw(m.uid).await {
                Ok(raw) => raw,
                Err(CoreError::NotFound) => return Ok(None),
                Err(e) => return Err(e),
            };
            let hash = blobs.put(&raw)?;
            store.store_body(
                acct,
                m.gm_msgid,
                &hash,
                raw.len() as u64,
                &crate::mime::parse(&raw),
            )?;
            raw
        }
    };
    Ok(import(&raw, blobs, me)?.map(|d| Draft {
        updated_at: m.date,
        ..d
    }))
}

/// The message in All Mail, if Gmail still has it as a draft. Leaves All
/// Mail selected.
async fn find_draft(imap: &mut impl ImapOps, gm_msgid: u64) -> Result<Option<MessageMeta>> {
    imap.select(SpecialUse::All).await?;
    let Some(uid) = imap.search_msgid(gm_msgid).await? else {
        return Ok(None);
    };
    Ok(imap
        .fetch_meta(uid..=uid)
        .await?
        .into_iter()
        .find(|m| m.gm_msgid == gm_msgid && is_draft(m)))
}

fn is_draft(m: &MessageMeta) -> bool {
    m.labels.iter().any(|l| l == DRAFT_LABEL)
}

// ---- Before a send ----

/// Whether the mail of draft `id` may go out: Gmail still has the draft as
/// Roligmail knows it. `false` if it was sent, deleted or changed there; then
/// the caller has to stop the send with [`Store::stop_send`].
pub async fn may_send(
    imap: &mut impl ImapOps,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    id: DraftId,
    me: &str,
) -> Result<bool> {
    let pending = store.pending_uploads(acct)?;
    if let Some(up) = pending.iter().find(|u| u.id == id) {
        settle(imap, store, blobs, acct, up, me).await?;
    }
    let linked = store.linked_drafts(acct)?;
    let Some(l) = linked.iter().find(|l| l.id == id) else {
        return Ok(true); // Gmail has no copy
    };
    if find_draft(imap, l.remote.gm_msgid).await?.is_some() {
        return Ok(true);
    }
    // Only opened in Gmail web? Then there is a new copy that says the same.
    let mut same = None;
    for uid in imap.search_thrid(l.remote.gm_thrid).await? {
        for m in imap.fetch_meta(uid..=uid).await? {
            if !is_draft(&m)
                || linked.iter().any(|o| o.remote.gm_msgid == m.gm_msgid)
                || store.is_own_leftover(acct, m.gm_msgid, m.message_id.as_deref())?
            {
                continue;
            }
            let raw = imap.fetch_raw(uid).await?;
            let remote = remote_draft(&m, import(&raw, blobs, me)?.as_ref());
            if !remote.digest.is_empty() && remote.digest == l.remote.digest {
                same = Some(remote);
            }
        }
    }
    match same {
        Some(remote) => {
            store.relink_draft(id, &remote)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

// ---- Copies to remove ----

/// Moves replaced, discarded and sent drafts to Trash in Gmail.
pub async fn empty_trash_list(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    now: i64,
) -> Result<()> {
    for due in store.due_draft_trash(acct, now)? {
        let msgid = match (due.gm_msgid, &due.message_id) {
            (Some(id), _) => Some(id),
            (None, Some(mid)) => {
                imap.select(SpecialUse::All).await?;
                match imap.search_message_id(mid).await?.last() {
                    Some(uid) => imap
                        .fetch_meta(*uid..=*uid)
                        .await?
                        .first()
                        .map(|m| m.gm_msgid),
                    // A copy cut off just now can show up later. After about
                    // 20 minutes it was never there.
                    None if due.attempts < 4 => {
                        store.retry_draft_trash(due.row, now + backoff(due.attempts))?;
                        continue;
                    }
                    None => None,
                }
            }
            (None, None) => None,
        };
        // Without the label it was sent, or is no draft for another reason:
        // then it is not ours to remove.
        let target = match msgid {
            Some(id) => find_draft(imap, id).await?,
            None => None,
        };
        // Gmail may have saved it again since the last pull: the row stays for
        // the next one, which would import that copy as a new draft.
        if target.is_none() && due.gm_msgid.is_some() && due.attempts == 0 {
            store.retry_draft_trash(due.row, now + backoff(0))?;
            continue;
        }
        if let Some(m) = target {
            match imap.move_uids(&[m.uid], SpecialUse::Trash).await {
                Ok(_) => {}
                Err(CoreError::Rejected(_) | CoreError::Throttled) => {
                    store.retry_draft_trash(due.row, now + backoff(due.attempts))?;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        store.finish_draft_trash(due.row)?;
    }
    Ok(())
}
