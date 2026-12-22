//! Events from the core to the UI.

use crate::{AuthError, CoreError};
use tokio::sync::broadcast;

const CAPACITY: usize = 256;

/// Why the last sync attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncProblem {
    /// No valid sign-in; sync waits for a new one.
    SignedOut,
    /// The Keychain could not be read; sync tries again.
    Keychain(String),
    /// Anything else, such as no network; sync tries again.
    Failed,
}

impl SyncProblem {
    pub(crate) fn of(e: &CoreError) -> Self {
        match e {
            CoreError::Auth(AuthError::InvalidGrant | AuthError::Denied(_)) => Self::SignedOut,
            CoreError::Auth(AuthError::Keychain(reason)) => Self::Keychain(reason.clone()),
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncHealth {
    /// Unix seconds of the last successful sync pass.
    pub last_success_at: Option<i64>,
    pub connected: bool,
    /// Set when no sync has succeeded for a while.
    pub warning: Option<String>,
    pub pending_bodies: u32,
    /// Queued or running actions not yet sent to Gmail.
    pub pending_ops: u32,
    /// Actions Gmail refused; their messages were put back.
    pub failed_ops: u32,
    /// Set from a failed attempt until the next successful pass. Only the
    /// running sync knows it: `MailService::health` leaves it empty.
    pub problem: Option<SyncProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreEvent {
    /// `gm_thrid`s whose list row changed. Empty: some did, but it is not
    /// known which.
    ThreadsChanged(Vec<u64>),
    /// `gm_msgid`s of new Inbox messages, each reported once.
    NewMail(Vec<u64>),
    SyncStatus(SyncHealth),
    /// The sign-in was revoked or expired; sync waits for a new sign-in.
    AuthRequired,
    /// A queued action failed for good; its messages were put back.
    OpFailed {
        thrid: u64,
        kind: String,
        subject: String,
    },
    /// A sent message reached Gmail; its draft is gone.
    Sent {
        draft_id: i64,
    },
    /// Gmail refused a message for good; the draft is back.
    SendFailed {
        draft_id: i64,
        reason: String,
    },
    /// A send failed for now and will be tried again; the mail is not out.
    SendRetrying {
        draft_id: i64,
        reason: String,
    },
    /// Local drafts changed: Gmail's version was taken over, or an upload
    /// ended.
    DraftsChanged,
    /// A queued send changed state (retry scheduled).
    OutboxChanged,
}

/// Broadcast channel for [`CoreEvent`]s. A slow receiver misses old events
/// (it gets `Lagged`) rather than blocking sync.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<CoreEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        EventBus {
            tx: broadcast::channel(CAPACITY).0,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.tx.subscribe()
    }

    pub fn emit(&self, event: CoreEvent) {
        // No subscriber is fine: nobody is listening yet.
        let _ = self.tx.send(event);
    }
}
