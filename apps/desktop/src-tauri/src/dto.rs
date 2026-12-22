//! What the window receives. Gmail ids exceed 2^53, so every id is a
//! decimal string here.

use rsmail_core::events::SyncHealth;
use rsmail_core::search::{SearchHit, Segment};
use rsmail_core::service::ThreadDetail;
use rsmail_core::store::{
    Action, Category, Flags, MessageSummary, Scope, Sender, ThreadCursor, ThreadSummary, View,
};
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

/// The folder an action works in: the view the user clicked in.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScopeName {
    Mail,
    Trash,
    Spam,
}

impl From<ScopeName> for Scope {
    fn from(s: ScopeName) -> Self {
        match s {
            ScopeName::Mail => Scope::Mail,
            ScopeName::Trash => Scope::Trash,
            ScopeName::Spam => Scope::Spam,
        }
    }
}

impl From<Scope> for ScopeName {
    fn from(s: Scope) -> Self {
        match s {
            Scope::Mail => ScopeName::Mail,
            Scope::Trash => ScopeName::Trash,
            Scope::Spam => ScopeName::Spam,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionName {
    Archive,
    Trash,
    Spam,
    NotSpam,
    Restore,
    DeleteForever,
    MarkRead,
    MarkUnread,
}

impl From<ActionName> for Action {
    fn from(a: ActionName) -> Self {
        match a {
            ActionName::Archive => Action::Archive,
            ActionName::Trash => Action::Trash,
            ActionName::Spam => Action::Spam,
            ActionName::NotSpam => Action::NotSpam,
            ActionName::Restore => Action::Restore,
            ActionName::DeleteForever => Action::DeleteForever,
            ActionName::MarkRead => Action::MarkRead,
            ActionName::MarkUnread => Action::MarkUnread,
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
    pub pending_ops: u32,
    pub failed_ops: u32,
}

impl From<SyncHealth> for Health {
    fn from(h: SyncHealth) -> Self {
        Health {
            last_success_at: h.last_success_at,
            connected: h.connected,
            warning: h.warning,
            pending_bodies: h.pending_bodies,
            sync_busy: false,
            pending_ops: h.pending_ops,
            failed_ops: h.failed_ops,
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
    pub participants: Vec<Sender>,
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub msgid: String,
    pub from: Sender,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub date: i64,
    pub snippet: Option<String>,
    pub has_attachments: bool,
    pub unread: bool,
}

impl From<MessageSummary> for Message {
    fn from(m: MessageSummary) -> Self {
        Message {
            msgid: m.gm_msgid.to_string(),
            from: m.from,
            to: m.to,
            cc: m.cc,
            date: m.date,
            snippet: m.snippet,
            has_attachments: m.has_attachments,
            unread: !m.flags.contains(Flags::SEEN),
        }
    }
}

#[derive(Serialize)]
pub struct ThreadDetailDto {
    pub thrid: String,
    pub subject: String,
    pub scope: ScopeName,
    /// Oldest first.
    pub messages: Vec<Message>,
}

impl From<ThreadDetail> for ThreadDetailDto {
    fn from(t: ThreadDetail) -> Self {
        ThreadDetailDto {
            thrid: t.thrid.to_string(),
            subject: t.subject,
            scope: t.scope.into(),
            messages: t.messages.into_iter().map(Into::into).collect(),
        }
    }
}

/// What the message toolbar needs once the body is local.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyInfo {
    /// Remote references blocked under the current policy.
    pub remote_count: u32,
    pub spam: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub idx: u32,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

pub fn parse_id(s: &str) -> Result<u64, String> {
    s.parse().map_err(|_| format!("bad id {s:?}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub thrid: String,
    pub msgid: String,
    pub from: Sender,
    pub date: i64,
    pub subject: Vec<Segment>,
    pub snippet: Vec<Segment>,
    pub has_attachments: bool,
}

impl From<SearchHit> for Hit {
    fn from(h: SearchHit) -> Self {
        Hit {
            thrid: h.thrid.to_string(),
            msgid: h.gm_msgid.to_string(),
            from: h.from,
            date: h.date,
            subject: h.subject,
            snippet: h.snippet,
            has_attachments: h.has_attachments,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIONS: [(&str, ActionName, Action); 8] = [
        ("archive", ActionName::Archive, Action::Archive),
        ("trash", ActionName::Trash, Action::Trash),
        ("spam", ActionName::Spam, Action::Spam),
        ("not_spam", ActionName::NotSpam, Action::NotSpam),
        ("restore", ActionName::Restore, Action::Restore),
        (
            "delete_forever",
            ActionName::DeleteForever,
            Action::DeleteForever,
        ),
        ("mark_read", ActionName::MarkRead, Action::MarkRead),
        ("mark_unread", ActionName::MarkUnread, Action::MarkUnread),
    ];

    #[test]
    fn action_names_round_trip() {
        for (wire, name, action) in ACTIONS {
            let json = format!("\"{wire}\"");
            assert_eq!(serde_json::from_str::<ActionName>(&json).unwrap(), name);
            assert_eq!(serde_json::to_string(&name).unwrap(), json);
            assert_eq!(Action::from(name), action);
        }
        assert!(serde_json::from_str::<ActionName>("\"notSpam\"").is_err());
    }

    #[test]
    fn scope_names_round_trip() {
        for (wire, name, scope) in [
            ("mail", ScopeName::Mail, Scope::Mail),
            ("trash", ScopeName::Trash, Scope::Trash),
            ("spam", ScopeName::Spam, Scope::Spam),
        ] {
            let json = format!("\"{wire}\"");
            assert_eq!(serde_json::from_str::<ScopeName>(&json).unwrap(), name);
            assert_eq!(serde_json::to_string(&name).unwrap(), json);
            assert_eq!(Scope::from(name), scope);
            assert_eq!(ScopeName::from(scope), name);
        }
    }
}
