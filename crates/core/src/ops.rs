//! Op runner: sends queued user actions to Gmail.
//!
//! Safety rule: an action only ever touches the messages the op names.
//! A UID from the queue is trusted only if the server's UIDVALIDITY is the
//! one recorded with that UID when the op was queued; otherwise (and for
//! UID 0, an unknown UIDVALIDITY, or a UID the server does not answer for)
//! the message is found again by `X-GM-MSGID`.

use crate::events::{CoreEvent, EventBus};
use crate::gmail::{ImapOps, SpecialUse};
use crate::store::{Flags, Op, OpKind, Prior, Store};
use crate::{AccountId, AuthError, CoreError, FolderId, Result};
use std::collections::HashMap;

const INBOX: &str = "\\Inbox";
const BACKOFF_MAX_SECS: i64 = 300;

/// What one `drain` call did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainReport {
    /// Ops that reached Gmail completely.
    pub done: u32,
    /// Ops that failed for good, in whole or in part.
    pub failed: u32,
    /// Threads whose rows the runner changed (reverts, and changes read
    /// back from Gmail when an op ended).
    pub threads: Vec<u64>,
}

/// What a run of one op found out.
#[derive(Default)]
struct Outcome {
    /// `(gm_msgid, folder, uid)` Gmail told us after a move.
    uids: Vec<(u64, FolderId, u32)>,
    /// Messages Gmail does not have (or we cannot place).
    missing: Vec<Prior>,
}

/// Runs every due op in id order. `Err` only when the connection needs to
/// be rebuilt or the sign-in is gone; the op stays queued then.
pub async fn drain(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    bus: &EventBus,
    now: i64,
) -> Result<DrainReport> {
    let mut report = DrainReport::default();
    for due in store.due_ops_lenient(acct, now)? {
        let op = match due {
            Ok(op) => op,
            Err((id, reason)) => {
                if store.start_op(id)? {
                    store.fail_op_row(id, &reason)?;
                    tracing::warn!(op = id, "action not readable");
                    report.failed += 1;
                }
                continue;
            }
        };
        if !store.start_op(op.id)? {
            continue;
        }
        match run_op(imap, store, acct, &op).await {
            Ok(out) => {
                settle(store, acct, bus, &op, out, &mut report)?;
                read_back(imap, store, acct, &op.messages, &mut report).await?;
            }
            Err(e) => match classify(&e) {
                Class::Permanent => {
                    let mut threads = store.revert_messages(acct, &op.messages)?;
                    store.fail_op_row(op.id, &e.to_string())?;
                    log_failure(&op, &e.class());
                    if op.kind == OpKind::DeleteForever {
                        // Its rows are gone locally and cannot be reverted:
                        // fetch what Gmail still has back in.
                        match restore_deleted(imap, store, acct, &op.messages).await {
                            Ok(t) => threads.extend(t),
                            Err(e) if matches!(classify(&e), Class::Fatal) => return Err(e),
                            // Sync would never fetch these old UIDs again:
                            // run the op once more after the reconnect.
                            Err(e) if matches!(classify(&e), Class::Reconnect) => {
                                requeue(store, &op, &e, now)?;
                                return Err(e);
                            }
                            // The op stays failed either way.
                            Err(_) => {}
                        }
                        threads.sort_unstable();
                        threads.dedup();
                    }
                    report.failed += 1;
                    report.threads.extend(&threads);
                    announce_failure(store, acct, bus, &op, &threads);
                    read_back(imap, store, acct, &op.messages, &mut report).await?;
                }
                Class::Transient => {
                    requeue(store, &op, &e, now)?;
                    break;
                }
                Class::Reconnect => {
                    requeue(store, &op, &e, now)?;
                    return Err(e);
                }
                Class::Fatal => {
                    // Not the op's fault: let it run again after restart.
                    store.requeue_running(acct)?;
                    return Err(e);
                }
            },
        }
    }
    report.threads.sort_unstable();
    report.threads.dedup();
    Ok(report)
}

enum Class {
    /// Gmail will never do this: revert and give up.
    Permanent,
    /// Try again later, stop for now.
    Transient,
    /// Try again later and tell the caller to reconnect.
    Reconnect,
    /// Local or auth failure: the caller deals with it.
    Fatal,
}

fn classify(e: &CoreError) -> Class {
    match e {
        CoreError::Rejected(_) | CoreError::NotFound | CoreError::Refused(_) => Class::Permanent,
        CoreError::Io(_) | CoreError::Imap(_) | CoreError::Auth(AuthError::Network(_)) => {
            Class::Reconnect
        }
        CoreError::Auth(_) | CoreError::Db(_) => Class::Fatal,
        _ => Class::Transient,
    }
}

fn requeue(store: &mut Store, op: &Op, e: &CoreError, now: i64) -> Result<()> {
    let delay = (1i64 << (op.attempts + 1).min(9)).min(BACKOFF_MAX_SECS);
    tracing::warn!(
        op = op.id,
        kind = kind_name(op.kind),
        class = e.class(),
        retry_in_s = delay,
        "action failed for now"
    );
    store.retry_op(op.id, &e.to_string(), now + delay)
}

/// Reads the flags and labels of an ended op's messages back from Gmail.
/// Sync leaves a row alone while an op is pending, so a change made in
/// Gmail meanwhile would otherwise wait for the next deep reconcile: the
/// revert of a failed op puts back older labels, and Gmail may not bump
/// MODSEQ for a STORE that changed nothing. Rows without a known UID are
/// left to sync. `Err` only when the connection or the store is gone.
async fn read_back(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    priors: &[Prior],
    report: &mut DrainReport,
) -> Result<()> {
    let mut by_folder: Vec<(FolderId, Vec<u32>)> = Vec::new();
    for p in priors {
        let Some((folder, uid)) = store.message_location(acct, p.gm_msgid)? else {
            continue;
        };
        if uid == 0 {
            continue;
        }
        match by_folder.iter_mut().find(|(f, _)| *f == folder) {
            Some((_, uids)) => uids.push(uid),
            None => by_folder.push((folder, vec![uid])),
        }
    }
    for (folder, uids) in by_folder {
        let Some(su) = store
            .folder_special_use(folder)?
            .and_then(|a| SpecialUse::from_attr(&a))
        else {
            continue;
        };
        let res = async {
            imap.select(su).await?;
            let mut updates = Vec::new();
            for uid in uids {
                updates.extend(imap.fetch_changed(0, uid..=uid).await?);
            }
            Ok::<_, CoreError>(updates)
        }
        .await;
        let updates = match res {
            Ok(u) => u,
            Err(e) if matches!(classify(&e), Class::Reconnect | Class::Fatal) => return Err(e),
            // The op is settled; the next deep reconcile catches up.
            Err(_) => continue,
        };
        let changed = store.apply_flag_updates(acct, folder, &updates)?;
        report.threads.extend(store.thread_ids(acct, &changed)?);
    }
    Ok(())
}

/// Records what a finished run did to the queue and the store.
fn settle(
    store: &mut Store,
    acct: AccountId,
    bus: &EventBus,
    op: &Op,
    out: Outcome,
    report: &mut DrainReport,
) -> Result<()> {
    if out.missing.is_empty() {
        store.finish_op_with_uids(acct, op.id, &out.uids)?;
        report.done += 1;
        return Ok(());
    }
    for (msgid, folder, uid) in &out.uids {
        store.set_uid(acct, *msgid, *folder, *uid)?;
    }
    let threads = store.revert_messages(acct, &out.missing)?;
    store.fail_op_row(op.id, "message not found on the mail server")?;
    log_failure(op, "not_found");
    report.failed += 1;
    report.threads.extend(&threads);
    announce_failure(store, acct, bus, op, &threads);
    Ok(())
}

fn log_failure(op: &Op, class: &str) {
    let kind = kind_name(op.kind);
    tracing::warn!(op = op.id, kind, class, "action failed for good");
}

fn announce_failure(store: &Store, acct: AccountId, bus: &EventBus, op: &Op, threads: &[u64]) {
    let subject = store
        .thread_messages(acct, op.thrid)
        .ok()
        .and_then(|m| m.into_iter().next())
        .map(|m| m.subject)
        .unwrap_or_default();
    if !threads.is_empty() {
        bus.emit(CoreEvent::ThreadsChanged(threads.to_vec()));
    }
    bus.emit(CoreEvent::OpFailed {
        thrid: op.thrid,
        kind: kind_name(op.kind).to_string(),
        subject,
    });
}

/// Fetches the headers of messages a failed delete forever removed from
/// the store and stores them again where Gmail has them (their prior
/// folder). Returns the touched threads. Call after the op left the
/// pending states, or the store skips the rows.
async fn restore_deleted(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    priors: &[Prior],
) -> Result<Vec<u64>> {
    let mut threads = Vec::new();
    for p in priors {
        if store.message_location(acct, p.gm_msgid)?.is_some() {
            continue;
        }
        let Some(su) = store
            .folder_special_use(p.folder)?
            .and_then(|a| SpecialUse::from_attr(&a))
        else {
            continue;
        };
        imap.select(su).await?;
        let Some(uid) = imap.search_msgid(p.gm_msgid).await? else {
            continue;
        };
        let metas: Vec<_> = imap
            .fetch_meta(uid..=uid)
            .await?
            .into_iter()
            .filter(|m| m.gm_msgid == p.gm_msgid)
            .collect();
        store.upsert_messages(acct, p.folder, &metas)?;
        threads.extend(metas.iter().map(|m| m.gm_thrid));
    }
    Ok(threads)
}

fn kind_name(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Archive => "archive",
        OpKind::Unarchive => "unarchive",
        OpKind::Trash => "trash",
        OpKind::Restore => "restore",
        OpKind::Spam => "spam",
        OpKind::NotSpam => "not_spam",
        OpKind::DeleteForever => "delete_forever",
        OpKind::SetSeen(true) => "seen",
        OpKind::SetSeen(false) => "unseen",
        OpKind::SetStarred(true) => "star",
        OpKind::SetStarred(false) => "unstar",
    }
}

/// Where a moving kind sends its messages.
fn destination(kind: OpKind) -> Option<SpecialUse> {
    match kind {
        OpKind::Trash => Some(SpecialUse::Trash),
        OpKind::Spam => Some(SpecialUse::Junk),
        OpKind::Restore | OpKind::NotSpam => Some(SpecialUse::All),
        _ => None,
    }
}

/// Whether the message must carry `\Inbox` after this op. Exact ops (from
/// Undo) follow the message's own target; others add it to all.
fn wants_inbox(op: &Op, p: &Prior) -> bool {
    if !op.exact {
        return true;
    }
    match op.targets.iter().find(|t| t.gm_msgid == p.gm_msgid) {
        Some(t) => t.labels.iter().any(|l| l == INBOX),
        None => true,
    }
}

/// `store` is `&mut` only so the future stays `Send` (a `Store` is not
/// `Sync`); it is read, not changed.
async fn run_op(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    op: &Op,
) -> Result<Outcome> {
    let mut out = Outcome::default();
    // Group by the folder the message is in on the server (its prior).
    let mut groups: Vec<(SpecialUse, FolderId, Vec<&Prior>)> = Vec::new();
    for p in &op.messages {
        let su = store
            .folder_special_use(p.folder)?
            .and_then(|a| SpecialUse::from_attr(&a));
        let Some(su) = su else {
            out.missing.push(p.clone());
            continue;
        };
        match groups.iter_mut().find(|g| g.1 == p.folder) {
            Some(g) => g.2.push(p),
            None => groups.push((su, p.folder, vec![p])),
        }
    }
    if op.kind == OpKind::DeleteForever
        && groups
            .iter()
            .any(|g| !matches!(g.0, SpecialUse::Trash | SpecialUse::Junk))
    {
        return Err(CoreError::Refused(
            "delete forever only in Trash or Spam".into(),
        ));
    }
    for (src, _, msgs) in groups {
        let info = imap.select(src).await?;
        let group = Group {
            src,
            msgs,
            uidvalidity: info.uidvalidity,
        };
        match op.kind {
            OpKind::Archive | OpKind::Unarchive | OpKind::SetSeen(_) | OpKind::SetStarred(_) => {
                run_store(imap, op, &group, &mut out).await?
            }
            OpKind::DeleteForever => run_delete(imap, &group).await?,
            _ => run_move(imap, &mut *store, acct, op, &group, &mut out).await?,
        }
    }
    Ok(out)
}

struct Group<'a> {
    src: SpecialUse,
    msgs: Vec<&'a Prior>,
    /// The server's UIDVALIDITY of `src` now.
    uidvalidity: u32,
}

impl Group<'_> {
    /// The queue's UID, if it was read under the server's UIDVALIDITY.
    fn known_uid(&self, p: &Prior) -> Option<u32> {
        (p.uid > 0 && p.uidvalidity != 0 && p.uidvalidity == self.uidvalidity).then_some(p.uid)
    }
}

/// Label or flag change in the selected folder.
async fn store_step(imap: &mut impl ImapOps, kind: OpKind, uids: &[u32]) -> Result<Vec<u32>> {
    match kind {
        OpKind::Archive => imap.store_labels(uids, false, &[INBOX]).await,
        OpKind::Unarchive => imap.store_labels(uids, true, &[INBOX]).await,
        OpKind::SetSeen(seen) => imap.store_flags(uids, seen, Flags::SEEN).await,
        OpKind::SetStarred(on) => imap.store_flags(uids, on, Flags::FLAGGED).await,
        _ => Ok(Vec::new()),
    }
}

async fn run_store(
    imap: &mut impl ImapOps,
    op: &Op,
    g: &Group<'_>,
    out: &mut Outcome,
) -> Result<()> {
    let msgs: Vec<&Prior> = g
        .msgs
        .iter()
        .copied()
        .filter(|p| op.kind != OpKind::Unarchive || wants_inbox(op, p))
        .collect();
    let known: Vec<(&Prior, u32)> = msgs
        .iter()
        .filter_map(|p| g.known_uid(p).map(|u| (*p, u)))
        .collect();
    let mut answered = Vec::new();
    if !known.is_empty() {
        let uids: Vec<u32> = known.iter().map(|k| k.1).collect();
        answered = store_step(imap, op.kind, &uids).await?;
    }
    // The rest: find them by message id, then act on what was found.
    let mut found: Vec<(&Prior, u32)> = Vec::new();
    for p in msgs {
        if known
            .iter()
            .any(|k| k.0.gm_msgid == p.gm_msgid && answered.contains(&k.1))
        {
            continue;
        }
        match imap.search_msgid(p.gm_msgid).await? {
            Some(uid) => found.push((p, uid)),
            None => out.missing.push(p.clone()),
        }
    }
    if !found.is_empty() {
        let uids: Vec<u32> = found.iter().map(|f| f.1).collect();
        let answered = store_step(imap, op.kind, &uids).await?;
        for (p, uid) in found {
            if answered.contains(&uid) {
                out.uids.push((p.gm_msgid, p.folder, uid));
            } else {
                out.missing.push(p.clone());
            }
        }
    }
    Ok(())
}

/// Delete forever: a message Gmail no longer has is already gone.
async fn run_delete(imap: &mut impl ImapOps, g: &Group<'_>) -> Result<()> {
    if !matches!(g.src, SpecialUse::Trash | SpecialUse::Junk) {
        return Err(CoreError::Refused(
            "delete forever only in Trash or Spam".into(),
        ));
    }
    let mut uids = Vec::new();
    for p in &g.msgs {
        match g.known_uid(p) {
            Some(u) => uids.push(u),
            None => uids.extend(imap.search_msgid(p.gm_msgid).await?),
        }
    }
    if !uids.is_empty() {
        imap.expunge_uids(&uids).await?;
    }
    Ok(())
}

async fn run_move(
    imap: &mut impl ImapOps,
    store: &mut Store,
    acct: AccountId,
    op: &Op,
    g: &Group<'_>,
    out: &mut Outcome,
) -> Result<()> {
    let Some(dest) = destination(op.kind) else {
        return Ok(());
    };
    if dest == g.src {
        return Ok(());
    }
    // New UID in the destination per message, if known; `None` = look up.
    let mut arrived: Vec<(&Prior, Option<u32>)> = Vec::new();
    let mut to_move: Vec<(&Prior, u32)> = Vec::new();
    let mut gone_from_src: Vec<&Prior> = Vec::new();

    let known: Vec<(&Prior, u32)> = g
        .msgs
        .iter()
        .filter_map(|p| g.known_uid(p).map(|u| (*p, u)))
        .collect();
    let mut pairs: HashMap<u32, u32> = HashMap::new();
    if !known.is_empty() {
        let uids: Vec<u32> = known.iter().map(|k| k.1).collect();
        pairs.extend(imap.move_uids(&uids, dest).await?);
    }
    for p in &g.msgs {
        if let Some(new) = g.known_uid(p).and_then(|u| pairs.get(&u)) {
            arrived.push((p, Some(*new)));
            continue;
        }
        match imap.search_msgid(p.gm_msgid).await? {
            Some(uid) => to_move.push((p, uid)),
            None => gone_from_src.push(p),
        }
    }
    if !to_move.is_empty() {
        let uids: Vec<u32> = to_move.iter().map(|m| m.1).collect();
        let pairs: HashMap<u32, u32> = imap.move_uids(&uids, dest).await?.into_iter().collect();
        for (p, uid) in to_move {
            arrived.push((p, pairs.get(&uid).copied()));
        }
    }
    // Not in the source: maybe already in the destination.
    arrived.extend(gone_from_src.into_iter().map(|p| (p, None)));

    let needs_label = matches!(op.kind, OpKind::Restore | OpKind::NotSpam);
    if arrived.iter().any(|a| a.1.is_none()) || (needs_label && !arrived.is_empty()) {
        imap.select(dest).await?;
        for a in &mut arrived {
            if a.1.is_none() {
                a.1 = imap.search_msgid(a.0.gm_msgid).await?;
            }
        }
    }
    let (arrived, lost): (Vec<_>, Vec<_>) = arrived.into_iter().partition(|a| a.1.is_some());
    out.missing.extend(lost.into_iter().map(|a| a.0.clone()));
    let arrived: Vec<(&Prior, u32)> = arrived
        .into_iter()
        .filter_map(|a| Some((a.0, a.1?)))
        .collect();

    if needs_label {
        let want: Vec<(&Prior, u32)> = arrived
            .iter()
            .copied()
            .filter(|(p, _)| wants_inbox(op, p))
            .collect();
        if !want.is_empty() {
            let uids: Vec<u32> = want.iter().map(|w| w.1).collect();
            let answered = imap.store_labels(&uids, true, &[INBOX]).await?;
            for (p, uid) in want {
                if !answered.contains(&uid) {
                    out.missing.push(p.clone());
                }
            }
        }
    }
    if let Some(dest_folder) = store.folder_id(acct, dest.attr())? {
        out.uids.extend(
            arrived
                .iter()
                .map(|(p, uid)| (p.gm_msgid, dest_folder, *uid)),
        );
    }
    Ok(())
}
