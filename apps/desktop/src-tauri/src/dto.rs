//! What the window receives. Gmail ids exceed 2^53, so every id is a
//! decimal string here.

use rsmail_core::events::SyncHealth;
use rsmail_core::store::{Category, View};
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
