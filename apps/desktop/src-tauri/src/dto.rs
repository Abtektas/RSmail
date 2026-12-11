//! What the window receives. Gmail ids exceed 2^53, so every id is a
//! decimal string here.

use rsmail_core::events::SyncHealth;
use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub last_success_at: Option<i64>,
    pub connected: bool,
    pub warning: Option<String>,
    pub pending_bodies: u32,
}

impl From<SyncHealth> for Health {
    fn from(h: SyncHealth) -> Self {
        Health {
            last_success_at: h.last_success_at,
            connected: h.connected,
            warning: h.warning,
            pending_bodies: h.pending_bodies,
        }
    }
}

pub fn ids(v: &[u64]) -> Vec<String> {
    v.iter().map(u64::to_string).collect()
}
