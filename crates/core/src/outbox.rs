//! Sends due outbox rows: never twice, never lost.
//!
//! A row that was attempted before (`attempts > 0`) may already be in
//! Gmail, because the connection can break after `DATA`. Such a row is
//! first looked up by its Message-ID (a transient failure is checked too:
//! the extra search is cheap and safe); only if Gmail does not have it is it
//! sent again.
//!
//! The draft is checked too: if Gmail no longer has it as Roligmail knows it,
//! the mail is held back. The phone can still send it right after that
//! check; IMAP has no lock against it.

use crate::blobs::BlobStore;
use crate::events::{CoreEvent, EventBus};
use crate::gmail::{ImapOps, SpecialUse};
use crate::smtp::{SmtpError, SmtpSender};
use crate::store::{OutboxRow, Store};
use crate::sync::drafts;
use crate::{AccountId, Result};

const CHANGED_IN_GMAIL: &str =
    "this draft was sent, changed or deleted elsewhere; check it before you send it again";

/// Seconds to wait before attempt `n + 1` after `n` failed attempts.
fn backoff(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => 30,
        2 => 60,
        3 => 300,
        _ => 900,
    }
}

/// Sends every due row. Returns how many reached Gmail. An IMAP error
/// (during the Sent check) puts the row back and is returned, so the caller
/// reconnects.
#[allow(clippy::too_many_arguments)]
pub async fn send_due(
    imap: &mut impl ImapOps,
    smtp: &dyn SmtpSender,
    store: &mut Store,
    blobs: &BlobStore,
    acct: AccountId,
    from: &str,
    bus: &EventBus,
    now: i64,
) -> Result<u32> {
    let mut sent = 0;
    for row in store.due_sends(acct, now)? {
        if !store.start_send(row.id)? {
            continue;
        }
        if row.attempts > 0 {
            match in_gmail(imap, &row).await {
                Ok(true) => {
                    done(store, bus, acct, &row, now)?;
                    sent += 1;
                    continue;
                }
                Ok(false) => {}
                Err(e) => {
                    // Not an attempt: keep the count, try again right away.
                    store.retry_send(row.id, &e.to_string(), now)?;
                    return Err(e);
                }
            }
        }
        // The same draft may have been sent, changed or deleted in Gmail.
        match drafts::may_send(imap, store, blobs, acct, row.draft_id, from).await {
            Ok(true) => {}
            Ok(false) => {
                store.stop_send(row.id, row.draft_id, CHANGED_IN_GMAIL, now)?;
                tracing::warn!(draft = row.draft_id.0, "send held back: changed in Gmail");
                bus.emit(CoreEvent::SendFailed {
                    draft_id: row.draft_id.0,
                    reason: CHANGED_IN_GMAIL.to_owned(),
                });
                continue;
            }
            Err(e) => {
                store.retry_send(row.id, &e.to_string(), now)?;
                return Err(e);
            }
        }
        // A broken row (lost raw message, unreadable recipients) fails on
        // its own; it must not stop the other rows or the sync pass.
        let raw = match blobs.get(&row.raw_blob) {
            Ok(raw) if !row.rcpt.is_empty() => raw,
            Ok(_) => {
                fail(store, bus, &row, "no_recipients", "no recipients stored")?;
                continue;
            }
            Err(e) => {
                fail(
                    store,
                    bus,
                    &row,
                    &e.class(),
                    &format!("the message could not be read: {e}"),
                )?;
                continue;
            }
        };
        match smtp.send(from, &row.rcpt, &raw).await {
            Ok(()) => {
                done(store, bus, acct, &row, now)?;
                sent += 1;
            }
            Err(ref e @ SmtpError::Permanent(ref reason)) => {
                fail(store, bus, &row, e.class(), reason)?
            }
            Err(e @ (SmtpError::Transient(_) | SmtpError::AfterData(_))) => {
                let next = now + backoff(row.attempts + 1);
                store.retry_send(row.id, &e.to_string(), next)?;
                tracing::warn!(
                    draft = row.draft_id.0,
                    class = e.class(),
                    failed_attempts = row.attempts + 1,
                    retry_in_s = next - now,
                    "send failed for now"
                );
                bus.emit(CoreEvent::SendRetrying {
                    draft_id: row.draft_id.0,
                    reason: e.to_string(),
                });
                bus.emit(CoreEvent::OutboxChanged);
            }
        }
    }
    Ok(sent)
}

/// The row will not be sent; its draft is the user's again. The log gets
/// `class`, not `reason`.
fn fail(
    store: &mut Store,
    bus: &EventBus,
    row: &OutboxRow,
    class: &str,
    reason: &str,
) -> Result<()> {
    store.fail_send(row.id, reason)?;
    tracing::warn!(draft = row.draft_id.0, class, "send failed for good");
    bus.emit(CoreEvent::SendFailed {
        draft_id: row.draft_id.0,
        reason: reason.to_owned(),
    });
    Ok(())
}

async fn in_gmail(imap: &mut impl ImapOps, row: &OutboxRow) -> Result<bool> {
    imap.select(SpecialUse::All).await?;
    let id = row.message_id.trim_matches(|c| c == '<' || c == '>');
    Ok(!imap
        .search_raw(&format!("rfc822msgid:{id}"))
        .await?
        .is_empty())
}

fn done(
    store: &mut Store,
    bus: &EventBus,
    acct: AccountId,
    row: &OutboxRow,
    now: i64,
) -> Result<()> {
    store.finish_send(acct, row.id, now)?;
    tracing::info!(
        draft = row.draft_id.0,
        failed_attempts = row.attempts,
        "sent"
    );
    bus.emit(CoreEvent::Sent {
        draft_id: row.draft_id.0,
    });
    Ok(())
}
