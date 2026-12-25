//! What the window receives. Every id is a string with the number of its
//! account in front ([`InAccount`]): two accounts can hold the same one, and
//! Gmail ids exceed 2^53.

use crate::platform::notifications::Permission;
use crate::state::SyncEvent;
use roligmail_core::accounts::{AccountNo, InAccount};
use roligmail_core::blobs::BlobHash;
use roligmail_core::compose::{AttachmentRef, Draft, DraftId, DraftKind, DraftSync};
use roligmail_core::events::{SyncHealth, SyncProblem};
use roligmail_core::search::{SearchHit, Segment};
use roligmail_core::service;
use roligmail_core::service::ThreadDetail;
use roligmail_core::smime::Trust;
use roligmail_core::store::{
    Action, Category, Flags, MessageSummary, Scope, Sender, ThreadCursor, ThreadSummary,
    Unfinished, View,
};
use serde::{Deserialize, Serialize};

/// A message or a thread.
pub type MailId = InAccount<u64>;
/// A row of the local database: a draft, a queued send or an action.
pub type RowId = InAccount<i64>;

/// `ids` without their account, which has to be `account`.
pub fn bare<T>(account: AccountNo, ids: Vec<InAccount<T>>) -> Result<Vec<T>, String> {
    ids.into_iter()
        .map(|i| match i.account == account {
            true => Ok(i.id),
            false => Err("an id of another account".to_owned()),
        })
        .collect()
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Account {
    pub number: AccountNo,
    pub email: String,
    /// `false`: its mail is on this Mac, but it could not be opened. Signing
    /// in again opens it.
    pub open: bool,
}

/// What removing an account would lose; see [`roligmail_core::accounts::Unsent`].
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Unsent {
    pub drafts: Vec<String>,
    pub sends: Vec<String>,
    pub actions: u32,
}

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
    /// The account signs in with an app password.
    pub app_password: bool,
    /// The account is at Microsoft and signs in with this app registration.
    pub microsoft: Option<MicrosoftClient>,
}

/// See [`roligmail_core::service::MicrosoftClient`].
#[derive(Serialize)]
pub struct MicrosoftClient {
    pub client: String,
    pub tenant: String,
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

/// The `sync-status` event.
#[derive(Serialize, Clone)]
pub struct SyncStatus {
    pub account: AccountNo,
    #[serde(flatten)]
    pub health: Health,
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
    Thread {
        account: AccountNo,
        thrid: MailId,
    },
    Primary {
        account: AccountNo,
    },
    /// The account alone: what the window shows of it stays.
    Account {
        account: AccountNo,
    },
    Diagnostics,
}

pub fn ids(account: AccountNo, v: &[u64]) -> Vec<MailId> {
    v.iter().map(|id| InAccount::new(account, *id)).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub last_date: i64,
    pub thrid: MailId,
}

impl Cursor {
    pub fn of(self, account: AccountNo) -> Result<ThreadCursor, String> {
        Ok(ThreadCursor {
            last_date: self.last_date,
            thrid: bare(account, vec![self.thrid])?[0],
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub thrid: MailId,
    pub last_date: i64,
    pub subject: String,
    pub participants: Vec<Sender>,
    pub unread: bool,
    pub message_count: u32,
    pub snippet: Option<String>,
    pub has_attachments: bool,
    pub starred: bool,
}

impl Thread {
    pub fn new(account: AccountNo, t: ThreadSummary) -> Self {
        Thread {
            thrid: InAccount::new(account, t.thrid),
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
    pub msgid: MailId,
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

impl Message {
    fn new(account: AccountNo, m: MessageSummary) -> Self {
        Message {
            msgid: InAccount::new(account, m.gm_msgid),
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
    pub thrid: MailId,
    pub subject: String,
    pub scope: ScopeName,
    /// Oldest first.
    pub messages: Vec<Message>,
}

impl ThreadDetailDto {
    pub fn new(account: AccountNo, t: ThreadDetail) -> Self {
        let message = |m| Message::new(account, m);
        ThreadDetailDto {
            thrid: InAccount::new(account, t.thrid),
            subject: t.subject,
            scope: t.scope.into(),
            messages: t.messages.into_iter().map(message).collect(),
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
    /// `None` for a mail without S/MIME.
    pub security: Option<Security>,
}

/// What S/MIME says about a mail; see [`roligmail_core::service::Security`].
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    pub encrypted: bool,
    pub open: bool,
    pub signature: Option<Signature>,
    pub problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub trust: &'static str,
    pub name: String,
    pub email: String,
    pub issuer: String,
}

impl From<service::Security> for Security {
    fn from(s: service::Security) -> Self {
        Security {
            encrypted: s.encrypted,
            open: s.open,
            signature: s.signature.map(|s| Signature {
                trust: match s.trust {
                    Trust::Good => "good",
                    Trust::UnknownIssuer => "unknown-issuer",
                    Trust::OtherSender => "other-sender",
                    Trust::Broken => "broken",
                    Trust::Unsupported => "unsupported",
                },
                name: s.name,
                email: s.email,
                issuer: s.issuer,
            }),
            problem: s.problem,
        }
    }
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub thrid: MailId,
    pub msgid: MailId,
    pub from: Sender,
    pub date: i64,
    pub subject: Vec<Segment>,
    pub snippet: Vec<Segment>,
    pub has_attachments: bool,
}

impl Hit {
    pub fn new(account: AccountNo, h: SearchHit) -> Self {
        Hit {
            thrid: InAccount::new(account, h.thrid),
            msgid: InAccount::new(account, h.gm_msgid),
            from: h.from,
            date: h.date,
            subject: h.subject,
            snippet: h.snippet,
            has_attachments: h.has_attachments,
        }
    }
}

/// A draft as the window edits it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftDto {
    /// The account it is written in and sent from. A draft that is not saved
    /// yet has no id that says so.
    pub account: AccountNo,
    pub id: Option<RowId>,
    pub kind: DraftKind,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub html: String,
    pub text: String,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub forward_of: Option<MailId>,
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
    #[serde(default)]
    pub sign: bool,
    #[serde(default)]
    pub encrypt: bool,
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

impl DraftDto {
    pub fn new(account: AccountNo, d: Draft) -> Self {
        DraftDto {
            account,
            id: d.id.map(|i| InAccount::new(account, i.0)),
            kind: d.kind,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            html: d.html,
            text: d.text,
            in_reply_to: d.in_reply_to,
            references: d.references,
            forward_of: d.forward_of.map(|i| InAccount::new(account, i)),
            attachments: d.attachments.into_iter().map(Into::into).collect(),
            updated_at: d.updated_at,
            rev: d.rev,
            from: d.from,
            removed: d.removed,
            sign: d.sign,
            encrypt: d.encrypt,
        }
    }
}

impl TryFrom<DraftDto> for Draft {
    type Error = String;

    /// Fails when its ids are not all of its account.
    fn try_from(d: DraftDto) -> Result<Self, String> {
        Ok(Draft {
            id: bare(d.account, d.id.into_iter().collect())?
                .pop()
                .map(DraftId),
            kind: d.kind,
            to: d.to,
            cc: d.cc,
            bcc: d.bcc,
            subject: d.subject,
            html: d.html,
            text: d.text,
            in_reply_to: d.in_reply_to,
            references: d.references,
            forward_of: bare(d.account, d.forward_of.into_iter().collect())?.pop(),
            attachments: d.attachments.into_iter().map(Into::into).collect(),
            updated_at: d.updated_at,
            rev: d.rev,
            from: d.from,
            removed: d.removed,
            sign: d.sign,
            encrypt: d.encrypt,
        })
    }
}

/// One row of the Drafts list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftSummaryDto {
    pub id: Option<RowId>,
    pub kind: DraftKind,
    pub to: Vec<String>,
    pub subject: String,
    pub preview: String,
    pub attachments: usize,
    pub updated_at: i64,
    pub rev: i64,
    /// It will be encrypted, so the server does not get it.
    pub local: bool,
    /// Gmail has the latest content.
    pub synced: bool,
    /// Why Gmail refused it.
    pub sync_error: Option<String>,
}

impl DraftSummaryDto {
    pub fn new(account: AccountNo, d: Draft, sync: DraftSync) -> Self {
        DraftSummaryDto {
            id: d.id.map(|i| InAccount::new(account, i.0)),
            kind: d.kind,
            preview: d.preview(120),
            to: d.to,
            subject: d.subject,
            attachments: d.attachments.len(),
            updated_at: d.updated_at,
            rev: d.rev,
            local: d.encrypt,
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
            sign: true,
            encrypt: true,
        }
    }

    fn second() -> AccountNo {
        AccountNo::new(2).unwrap()
    }

    #[test]
    fn draft_dto_round_trip() {
        let dto = DraftDto::new(second(), draft());
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["account"], 2);
        assert_eq!(json["id"], "2-5");
        assert_eq!(json["kind"], "reply_all");
        assert_eq!(json["forwardOf"], "2-18446744073709551000");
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
        let mut json = serde_json::json!({
            "account": 1, "id": null, "kind": "new", "to": ["a@x.com"], "cc": [], "bcc": [],
            "subject": "s", "html": "<p></p>", "text": "", "inReplyTo": null,
            "references": null, "forwardOf": null, "attachments": [], "updatedAt": 0
        });
        let d = Draft::try_from(serde_json::from_value::<DraftDto>(json.clone()).unwrap()).unwrap();
        assert_eq!(d.id, None);
        assert_eq!(d.to, ["a@x.com"]);
        json.as_object_mut().unwrap().remove("account");
        assert!(serde_json::from_value::<DraftDto>(json).is_err());
    }

    #[test]
    fn a_draft_with_an_id_of_another_account_is_refused() {
        let dto = || DraftDto::new(second(), draft());
        let (mut id, mut original) = (dto(), dto());
        id.id = Some(InAccount::new(AccountNo::FIRST, 5));
        original.forward_of = Some(InAccount::new(AccountNo::FIRST, 7));
        assert!(Draft::try_from(dto()).is_ok());
        assert!(Draft::try_from(id).is_err());
        assert!(Draft::try_from(original).is_err());
    }

    #[test]
    fn sync_status_names_the_account_beside_the_health() {
        let health = SyncHealth {
            last_success_at: Some(5),
            connected: true,
            warning: None,
            pending_bodies: 0,
            pending_ops: 0,
            failed_ops: 0,
            problem: None,
        };
        let json = serde_json::to_value(SyncStatus {
            account: second(),
            health: health.into(),
        })
        .unwrap();
        assert_eq!(
            (&json["account"], &json["lastSuccessAt"]),
            (&2.into(), &5.into())
        );
    }

    #[test]
    fn draft_summary_shape() {
        let sync = DraftSync {
            synced: true,
            ..Default::default()
        };
        let json = serde_json::to_value(DraftSummaryDto::new(second(), draft(), sync)).unwrap();
        assert_eq!(json["id"], "2-5");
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
