//! What the window receives. Gmail ids exceed 2^53, so every id is a
//! decimal string here.

use rsmail_core::events::SyncHealth;
use rsmail_core::store::{Category, ThreadCursor, ThreadSummary, View};
use serde::{Deserialize, Serialize};

/// The six views of the sidebar and the inbox tabs.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ViewName {
    Primary,
    Promotions,
    Sent,
    All,
    Spam,
    Trash,
}

impl From<ViewName> for View {
    fn from(v: ViewName) -> Self {
        match v {
            ViewName::Primary => View::Inbox(Category::Primary),
            ViewName::Promotions => View::Inbox(Category::Promotions),
            ViewName::Sent => View::Sent,
            ViewName::All => View::All,
            ViewName::Spam => View::Spam,
            ViewName::Trash => View::Trash,
        }
    }
}

#[derive(Serialize)]
pub struct Counts {
    pub primary: u32,
    pub promotions: u32,
    pub spam: u32,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub last_success_at: Option<i64>,
    pub connected: bool,
    pub warning: Option<String>,
    pub pending_bodies: u32,
    /// Another process holds the sync lock; set by the `health` command.
    pub sync_busy: bool,
}

impl From<SyncHealth> for Health {
    fn from(h: SyncHealth) -> Self {
        Health {
            last_success_at: h.last_success_at,
            connected: h.connected,
            warning: h.warning,
            pending_bodies: h.pending_bodies,
            sync_busy: false,
        }
    }
}

pub fn ids(v: &[u64]) -> Vec<String> {
    v.iter().map(u64::to_string).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub last_date: i64,
    pub thrid: String,
}

impl TryFrom<Cursor> for ThreadCursor {
    type Error = String;
    fn try_from(c: Cursor) -> Result<Self, String> {
        Ok(ThreadCursor {
            last_date: c.last_date,
            thrid: c.thrid.parse().map_err(|_| "bad cursor".to_owned())?,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub thrid: String,
    pub last_date: i64,
    pub subject: String,
    pub participants: String,
    pub unread: bool,
    pub message_count: u32,
    pub snippet: Option<String>,
    pub has_attachments: bool,
}

impl From<ThreadSummary> for Thread {
    fn from(t: ThreadSummary) -> Self {
        Thread {
            thrid: t.thrid.to_string(),
            last_date: t.last_date,
            subject: t.subject,
            participants: t.participants,
            unread: t.unread_count > 0,
            message_count: t.message_count,
            snippet: t.snippet,
            has_attachments: t.has_attachments,
        }
    }
}
