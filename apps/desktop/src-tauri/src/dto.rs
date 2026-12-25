//! What the window receives. Gmail ids exceed 2^53, so every id is a
//! decimal string here.

use crate::platform::notifications::Permission;
use crate::state::SyncEvent;
use roligmail_core::blobs::BlobHash;
use roligmail_core::compose::{AttachmentRef, Draft, DraftId, DraftKind, DraftSync};
use roligmail_core::events::{SyncHealth, SyncProblem};
use roligmail_core::search::{SearchHit, Segment};
use roligmail_core::service::ThreadDetail;
use roligmail_core::store::{
    Action, Category, Flags, MessageSummary, Scope, Sender, ThreadCursor, ThreadSummary,
    Unfinished, View,
};
use serde::{Deserialize, Serialize};

/// Which version of a mail the frame shows.
#[derive(Deserialize, Clone, Copy)]
pub struct Show {
    plain: bool,
    images: bool,
    quotes: bool,
}

impl From<Show> for roligmail_core::service::Show {
    fn from(s: Show) -> Self {
        Self {
            plain: s.plain,
            images: s.images,
            quotes: s.quotes,
        }
    }
}

/// The views of the sidebar and the inbox tabs.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ViewName {
    Primary,
    Promotions,
    Starred,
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
            ViewName::Starred => View::Starred,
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
    Star,
    Unstar,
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
            ActionName::Star => Action::Star,
            ActionName::Unstar => Action::Unstar,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInWays {
    /// A Google client file is there.
    pub google: bool,
    /// The open account signs in with an app password.
    pub app_password: bool,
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
    pub problem: Option<Problem>,
}

/// Why sync fails: `{ kind, detail? }`.
#[derive(Serialize, Clone)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum Problem {
    SignedOut,
    Keychain(String),
    Failed(String),
}

impl From<SyncProblem> for Problem {
    fn from(p: SyncProblem) -> Self {
        match p {
            SyncProblem::SignedOut => Problem::SignedOut,
            SyncProblem::Keychain(reason) => Problem::Keychain(reason),
            SyncProblem::Failed(reason) => Problem::Failed(reason),
        }
    }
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
            problem: h.problem.map(Into::into),
        }
    }
}

/// What the Diagnostics screen shows. Error texts come from servers: the
/// window shows them as plain text, and they never go to the log.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub health: Health,
    /// Newest first.
    pub history: Vec<SyncEventDto>,
    pub actions: Vec<UnfinishedDto>,
    pub notifications: PermissionName,
    pub version: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEventDto {
    pub at: i64,
    pub problem: Option<Problem>,
    pub warning: Option<String>,
    pub pending_bodies: u32,
}

impl From<SyncEvent> for SyncEventDto {
    fn from(e: SyncEvent) -> Self {
        SyncEventDto {
            at: e.at,
            problem: e.health.problem.map(Into::into),
            warning: e.health.warning,
            pending_bodies: e.health.pending_bodies,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnfinishedDto {
    pub kind: String,
    pub failed: bool,
    pub created_at: i64,
    pub attempts: u32,
    pub error: Option<String>,
}

impl From<Unfinished> for UnfinishedDto {
    fn from(a: Unfinished) -> Self {
        UnfinishedDto {
            kind: a.kind,
            failed: a.failed,
            created_at: a.created_at,
            attempts: a.attempts,
            error: a.error,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionName {
    Unavailable,
    NotAsked,
    Denied,
    Allowed,
    Unknown,
}

impl From<Permission> for PermissionName {
    fn from(p: Permission) -> Self {
        match p {
            Permission::Unavailable => Self::Unavailable,
            Permission::NotAsked => Self::NotAsked,
            Permission::Denied => Self::Denied,
            Permission::Allowed => Self::Allowed,
            Permission::Unknown => Self::Unknown,
        }
    }
}

/// Where a clicked notification or the tray menu leads.
#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Thread { thrid: String },
    Primary,
    Diagnostics,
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
    pub starred: bool,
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
            starred: t.starred,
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
    pub starred: bool,
    pub draft: bool,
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
            starred: m.flags.contains(Flags::FLAGGED),
            draft: m.labels.iter().any(|l| l == "\\Draft"),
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
    /// Remote references blocked, zero where images are allowed.
    pub remote_count: u32,
    pub spam: bool,
    pub attachments: Vec<Attachment>,
    /// The characters to keep free for a summary that will probably come.
    pub summary_room: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub idx: u32,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Opening it needs a confirmation.
    pub risky: bool,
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

/// A draft as the window edits it. Ids are strings: JavaScript numbers
/// lose precision above 2^53.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftDto {
    pub id: Option<String>,
    pub kind: DraftKind,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub html: String,
    pub text: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub forward_of: Option<String>,
    pub attachments: Vec<AttachmentDto>,
    pub updated_at: i64,
    /// The saved revision this copy started from; 0 before the first save.
    #[serde(default)]
    pub rev: i64,
    /// Sender, if it is not the account address.
    #[serde(default)]
    pub from: Option<String>,
    /// Sent or deleted in Gmail: it may have gone out already.
    #[serde(default)]
    pub removed: bool,
}

/// A file attached to a draft. `blob` names bytes already in the store;
/// the bytes themselves never cross the bridge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub blob: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Set for an image the body shows by `cid:`.
    #[serde(default)]
    pub content_id: Option<String>,
}

impl From<AttachmentRef> for AttachmentDto {
    fn from(a: AttachmentRef) -> Self {
        AttachmentDto {
            blob: a.blob.0,
            name: a.name,
            mime: a.mime,
            size: a.size,
            content_id: a.content_id,
        }
    }
}

impl From<AttachmentDto> for AttachmentRef {
    fn from(a: AttachmentDto) -> Self {
        AttachmentRef {
            blob: BlobHash(a.blob),
            name: a.name,
            mime: a.mime,
            size: a.size,
            content_id: a.content_id,
        }
    }
}

impl From<Draft> for DraftDto {
    fn from(d: Draft) -> Self {
        DraftDto {
            id: d.id.map(|i| i.0.to_string()),
            kind: d.kind,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            html: d.html,
            text: d.text,
            in_reply_to: d.in_reply_to,
            references: d.references,
            forward_of: d.forward_of.map(|i| i.to_string()),
            attachments: d.attachments.into_iter().map(Into::into).collect(),
            updated_at: d.updated_at,
            rev: d.rev,
            from: d.from,
            removed: d.removed,
        }
    }
}

impl TryFrom<DraftDto> for Draft {
    type Error = String;

    fn try_from(d: DraftDto) -> Result<Self, String> {
        Ok(Draft {
            id: d.id.as_deref().map(parse_draft_id).transpose()?,
            kind: d.kind,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            html: d.html,
            text: d.text,
            in_reply_to: d.in_reply_to,
            references: d.references,
            forward_of: d.forward_of.as_deref().map(parse_id).transpose()?,
            attachments: d.attachments.into_iter().map(Into::into).collect(),
            updated_at: d.updated_at,
            rev: d.rev,
            from: d.from,
            removed: d.removed,
        })
    }
}

pub fn parse_draft_id(s: &str) -> Result<DraftId, String> {
    s.parse().map(DraftId).map_err(|_| format!("bad id {s:?}"))
}

/// One row of the Drafts list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftSummaryDto {
    pub id: String,
    pub kind: DraftKind,
    pub to: Vec<String>,
    pub subject: String,
    pub preview: String,
    pub attachments: usize,
    pub updated_at: i64,
    pub rev: i64,
    /// Gmail has the latest content.
    pub synced: bool,
    /// Why Gmail refused it.
    pub sync_error: Option<String>,
}

impl From<(Draft, DraftSync)> for DraftSummaryDto {
    fn from((d, sync): (Draft, DraftSync)) -> Self {
        DraftSummaryDto {
            id: d.id.map(|i| i.0.to_string()).unwrap_or_default(),
            kind: d.kind,
            preview: d.preview(120),
            to: d.to,
            subject: d.subject,
            attachments: d.attachments.len(),
            updated_at: d.updated_at,
            rev: d.rev,
            synced: sync.synced,
            sync_error: sync.error,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn problem_reaches_the_window_as_kind_and_detail() {
        let json = |p| serde_json::to_value(super::Problem::from(p)).unwrap();
        assert_eq!(
            json(super::SyncProblem::SignedOut),
            serde_json::json!({ "kind": "signed_out" })
        );
        assert_eq!(
            json(super::SyncProblem::Keychain("locked".into())),
            serde_json::json!({ "kind": "keychain", "detail": "locked" })
        );
        assert_eq!(
            json(super::SyncProblem::Failed("no route".into())),
            serde_json::json!({ "kind": "failed", "detail": "no route" })
        );
    }

    use super::*;

    const ACTIONS: [(&str, ActionName, Action); 10] = [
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
        ("star", ActionName::Star, Action::Star),
        ("unstar", ActionName::Unstar, Action::Unstar),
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

    fn draft() -> Draft {
        Draft {
            id: Some(DraftId(5)),
            kind: DraftKind::ReplyAll,
            to: vec!["Ali <ali@x.com>".into()],
            cc: vec!["c@x.com".into()],
            bcc: vec![],
            subject: "Re: hi".into(),
            html: "<p>hi</p>".into(),
            text: String::new(),
            in_reply_to: Some("<m@x>".into()),
            references: Some("<r@x> <m@x>".into()),
            forward_of: Some(18_446_744_073_709_551_000),
            attachments: vec![AttachmentRef {
                blob: BlobHash("a".repeat(64)),
                name: "r.pdf".into(),
                mime: "application/pdf".into(),
                size: 12,
                content_id: Some("img1@x".into()),
            }],
            updated_at: 99,
            rev: 4,
            from: Some("work@x.com".into()),
            removed: true,
        }
    }

    #[test]
    fn draft_dto_round_trip() {
        let dto = DraftDto::from(draft());
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["id"], "5");
        assert_eq!(json["kind"], "reply_all");
        assert_eq!(json["forwardOf"], "18446744073709551000");
        assert_eq!(json["inReplyTo"], "<m@x>");
        assert_eq!(json["attachments"][0]["blob"], "a".repeat(64));
        assert_eq!(json["attachments"][0]["size"], 12);
        assert_eq!(json["attachments"][0]["contentId"], "img1@x");
        assert_eq!(json["updatedAt"], 99);
        assert_eq!(json["rev"], 4);
        assert_eq!(json["from"], "work@x.com");
        assert_eq!(json["removed"], true);
        let back: DraftDto = serde_json::from_value(json).unwrap();
        assert_eq!(Draft::try_from(back).unwrap(), draft());
    }

    #[test]
    fn new_draft_from_window_has_no_id() {
        let json = serde_json::json!({
            "id": null, "kind": "new", "to": ["a@x.com"], "cc": [], "bcc": [],
            "subject": "s", "html": "<p></p>", "text": "", "inReplyTo": null,
            "references": null, "forwardOf": null, "attachments": [], "updatedAt": 0
        });
        let d = Draft::try_from(serde_json::from_value::<DraftDto>(json).unwrap()).unwrap();
        assert_eq!(d.id, None);
        assert_eq!(d.to, ["a@x.com"]);
        let mut bad = DraftDto::from(draft());
        bad.id = Some("x".into());
        assert!(Draft::try_from(bad).is_err());
    }

    #[test]
    fn draft_summary_shape() {
        let json = serde_json::to_value(DraftSummaryDto::from((
            draft(),
            DraftSync {
                synced: true,
                ..Default::default()
            },
        )))
        .unwrap();
        assert_eq!(json["id"], "5");
        assert_eq!(json["subject"], "Re: hi");
        assert_eq!(json["to"][0], "Ali <ali@x.com>");
        assert_eq!(json["preview"], "hi");
        assert_eq!(json["attachments"], 1);
        assert_eq!(json["synced"], true);
        assert!(json["syncError"].is_null());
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
