//! A Microsoft 365 mailbox against a made-up Microsoft Graph: what the server
//! holds and what the app shows must end up the same, and no mail may go out
//! twice.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use mail_parser_lite::header;
use roligmail_core::auth::{MemoryStore, OAuthClient, SecretStore, TokenManager};
use roligmail_core::blobs::BlobStore;
use roligmail_core::compose::Draft;
use roligmail_core::gmail::{Idle, IdleOutcome, ImapOps, SpecialUse};
use roligmail_core::microsoft::{GraphSender, GraphSession, Mailbox};
use roligmail_core::service::MailService;
use roligmail_core::smtp::{SmtpError, SmtpSender};
use roligmail_core::store::{Action, Category, Scope, Store, ThreadSummary, View};
use roligmail_core::sync::{drafts, incremental};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use wiremock::matchers::{any, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const ME: &str = "me@company.example";
const LATER: i64 = 4_000_000_000;
/// Messages in one page of the made-up server.
const PAGE: usize = 2;

/// Enough of a mail for the made-up server.
mod mail_parser_lite {
    pub fn header(raw: &str, name: &str) -> Option<String> {
        let head = raw.split("\r\n\r\n").next()?.replace("\r\n ", " ");
        let head = head.replace("\r\n\t", " ");
        head.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}: ")))
            .map(|v| v.trim().to_owned())
    }
}

struct Message {
    folder: String,
    json: Map<String, Value>,
    raw: Vec<u8>,
}

#[derive(Default)]
struct State {
    /// Id to name and parent.
    folders: BTreeMap<String, (String, String)>,
    messages: BTreeMap<String, Message>,
    /// What happened: the folder whose list changed, and the message.
    log: Vec<(String, String)>,
    /// The first entry of `log` that delta queries still know.
    oldest: usize,
    made: usize,
    /// Answers to give before anything else, by a part of `METHOD path`; with
    /// `true` the request is carried out all the same.
    faults: Vec<(String, u16, bool)>,
    calls: Vec<String>,
    /// Mail that left: its recipients.
    sent: Vec<Vec<String>>,
    /// Exchange gives drafts a Message-ID of its own.
    own_ids: bool,
}

impl State {
    fn touch(&mut self, id: &str) {
        let n = self.log.len();
        let m = self.messages.get_mut(id).unwrap();
        m.json.insert("changeKey".into(), format!("ck{n}").into());
        let folder = m.folder.clone();
        self.log.push((folder, id.to_owned()));
    }

    fn place(&mut self, id: &str, folder: &str) {
        let m = self.messages.get_mut(id).unwrap();
        let old = std::mem::replace(&mut m.folder, folder.to_owned());
        self.log.push((old, id.to_owned()));
        self.touch(id);
    }

    fn remove(&mut self, id: &str) {
        let m = self.messages.remove(id).unwrap();
        self.log.push((m.folder, id.to_owned()));
    }

    fn add(&mut self, folder: &str, json: Value, raw: &str) -> String {
        self.made += 1;
        let id = format!("AAk{}=", self.made);
        let mut all = json!({
            "conversationId": format!("conv{}", self.made),
            "receivedDateTime": time(self.made as i64),
            "subject": "",
            "isRead": false,
            "isDraft": false,
            "flag": { "flagStatus": "notFlagged" },
            "hasAttachments": false,
            "internetMessageId": format!("<m{}@example.com>", self.made),
            "from": person("Anna", "anna@example.com"),
            "toRecipients": [person("", ME)],
            "ccRecipients": [],
            "bccRecipients": [],
        });
        all.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        let message = Message {
            folder: folder.to_owned(),
            json: all.as_object().unwrap().clone(),
            raw: raw.as_bytes().to_vec(),
        };
        self.messages.insert(id.clone(), message);
        self.touch(&id);
        id
    }

    fn told(&self, id: &str) -> Value {
        let m = &self.messages[id];
        let mut json = m.json.clone();
        json.insert("id".into(), id.into());
        json.insert("parentFolderId".into(), m.folder.clone().into());
        Value::Object(json)
    }
}

fn time(n: i64) -> String {
    let (h, m) = (n / 60, n % 60);
    format!("2026-01-01T{h:02}:{m:02}:00Z")
}

fn person(name: &str, address: &str) -> Value {
    let name = if name.is_empty() { address } else { name };
    json!({ "emailAddress": { "name": name, "address": address } })
}

fn people(header: Option<String>) -> Value {
    let header = header.unwrap_or_default();
    let list = header.split(',').filter(|a| a.contains('@'));
    list.map(|a| {
        let address = a.rsplit('<').next().unwrap();
        person("", address.trim_matches([' ', '<', '>', '"']))
    })
    .collect()
}

#[derive(Clone, Default)]
struct Server(Arc<Mutex<State>>);

impl Server {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn list(&self, base: &str, folder: &str, query: &BTreeMap<String, String>) -> ResponseTemplate {
        let s = self.state();
        let link = |kind: &str, token: String| {
            let to = format!("{base}/me/mailFolders/{folder}/messages/delta?token={token}");
            (kind.to_owned(), Value::String(to))
        };
        let token = query.get("token").map(|t| t.split_once(':').unwrap());
        let (entries, next): (Vec<Value>, _) = match token {
            // The first list, in pages: `p<messages told>:<log when it began>`.
            None | Some(("p", _)) => {
                let (from, began) = match token {
                    Some((_, rest)) => {
                        let (from, began) = rest.split_once('-').unwrap();
                        (from.parse().unwrap(), began.parse().unwrap())
                    }
                    None => (0, s.log.len()),
                };
                let mut ids: Vec<&String> = s
                    .messages
                    .iter()
                    .filter(|(_, m)| m.folder == folder)
                    .map(|(id, _)| id)
                    .collect();
                ids.sort_by_key(|id| {
                    std::cmp::Reverse(s.messages[*id].json["receivedDateTime"].to_string())
                });
                let page = ids.iter().skip(from).take(PAGE);
                let page = page.map(|id| s.told(id)).collect();
                let next = if ids.len() > from + PAGE {
                    link("@odata.nextLink", format!("p:{}-{began}", from + PAGE))
                } else {
                    link("@odata.deltaLink", format!("d:{began}"))
                };
                (page, next)
            }
            Some((_, since)) => {
                let since: usize = since.parse().unwrap();
                if since < s.oldest {
                    let e = json!({ "error": { "code": "SyncStateNotFound", "message": "" } });
                    return ResponseTemplate::new(410).set_body_json(e);
                }
                let mut ids: Vec<&String> = Vec::new();
                for (f, id) in &s.log[since..] {
                    if f == folder && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                let entry = |id: &String| match s.messages.get(id) {
                    Some(m) if m.folder == folder => s.told(id),
                    _ => json!({ "id": id, "@removed": { "reason": "deleted" } }),
                };
                let next = link("@odata.deltaLink", format!("d:{}", s.log.len()));
                (ids.into_iter().map(entry).collect(), next)
            }
        };
        let mut body = json!({ "value": entries });
        body[next.0] = next.1;
        ResponseTemplate::new(200).set_body_json(body)
    }

    fn answer(&self, req: &Request) -> ResponseTemplate {
        let base = format!("http://{}/v1.0", req.headers["host"].to_str().unwrap());
        let query: BTreeMap<String, String> = req.url.query_pairs().into_owned().collect();
        let path = req.url.path().strip_prefix("/v1.0/me/").unwrap();
        let decoded = path.replace("%3D", "=");
        let parts: Vec<&str> = decoded.split('/').collect();
        let gone = || {
            let e = json!({ "error": { "code": "ErrorItemNotFound", "message": "" } });
            ResponseTemplate::new(404).set_body_json(e)
        };
        let ok = |v: Value| ResponseTemplate::new(200).set_body_json(v);
        let body = || serde_json::from_slice::<Value>(&req.body).unwrap();
        match (req.method.as_str(), &parts[..]) {
            ("GET", ["mailFolders", "delta"]) => {
                let s = self.state();
                let all: Vec<Value> = s
                    .folders
                    .iter()
                    .map(|(id, (name, parent))| {
                        json!({ "id": id, "displayName": name, "parentFolderId": parent })
                    })
                    .collect();
                ok(json!({
                    "value": all,
                    "@odata.deltaLink": format!("{base}/me/mailFolders/delta?token=all"),
                }))
            }
            ("GET", ["mailFolders", name]) => match self.state().folders.contains_key(*name) {
                true => ok(json!({ "id": name })),
                false => gone(),
            },
            ("GET", ["mailFolders", folder, "messages", "delta"]) => {
                self.list(&base, folder, &query)
            }
            ("GET", ["messages"]) => {
                let s = self.state();
                let wanted = |id: &&String| match (query.get("$filter"), query.get("$search")) {
                    (Some(f), _) => {
                        let mid = s.messages[*id].json["internetMessageId"].as_str().unwrap();
                        *f == format!("internetMessageId eq '{mid}'")
                    }
                    (_, Some(q)) => {
                        let subject = s.messages[*id].json["subject"].to_string();
                        subject.contains(q.trim_matches('"'))
                    }
                    _ => true,
                };
                let hits: Vec<Value> = s
                    .messages
                    .keys()
                    .filter(wanted)
                    .map(|id| s.told(id))
                    .collect();
                ok(json!({ "value": hits }))
            }
            ("POST", ["messages"]) => {
                assert_eq!(req.headers["content-type"], "text/plain");
                let raw = String::from_utf8(STANDARD.decode(&req.body).unwrap()).unwrap();
                let mut s = self.state();
                let mut json = json!({
                    "isDraft": true, "isRead": true,
                    "from": person("", ME),
                    "subject": header(&raw, "Subject").unwrap_or_default(),
                    "toRecipients": people(header(&raw, "To")),
                    "ccRecipients": people(header(&raw, "Cc")),
                });
                if !s.own_ids {
                    json["internetMessageId"] = header(&raw, "Message-ID").unwrap().into();
                }
                let id = s.add("drafts", json, &raw);
                ResponseTemplate::new(201).set_body_json(s.told(&id))
            }
            (verb, ["messages", id, rest @ ..]) => {
                let mut s = self.state();
                if !s.messages.contains_key(*id) {
                    return gone();
                }
                match (verb, rest) {
                    ("GET", []) => ok(s.told(id)),
                    ("GET", ["$value"]) => {
                        ResponseTemplate::new(200).set_body_bytes(s.messages[*id].raw.clone())
                    }
                    ("PATCH", []) => {
                        let change = body().as_object().unwrap().clone();
                        s.messages.get_mut(*id).unwrap().json.extend(change);
                        s.touch(id);
                        ok(s.told(id))
                    }
                    ("POST", ["move"]) => {
                        let to = body()["destinationId"].as_str().unwrap().to_owned();
                        assert!(s.folders.contains_key(&to), "{to}");
                        s.place(id, &to);
                        ResponseTemplate::new(201).set_body_json(s.told(id))
                    }
                    ("POST", ["send"]) => {
                        assert_eq!(req.headers["content-length"], "0");
                        let m = s.messages.get_mut(*id).unwrap();
                        assert_eq!(m.json["isDraft"], true, "sent twice");
                        m.json.insert("isDraft".into(), false.into());
                        let mut to = Vec::new();
                        for k in ["toRecipients", "ccRecipients", "bccRecipients"] {
                            for r in m.json[k].as_array().unwrap() {
                                to.push(r["emailAddress"]["address"].as_str().unwrap().to_owned());
                            }
                        }
                        s.sent.push(to);
                        s.place(id, "sentitems");
                        ResponseTemplate::new(202)
                    }
                    ("DELETE", []) => {
                        s.remove(id);
                        ResponseTemplate::new(204)
                    }
                    other => panic!("not made up: {other:?}"),
                }
            }
            other => panic!("not made up: {other:?}"),
        }
    }
}

impl Respond for Server {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let prefer = req.headers["prefer"].to_str().unwrap();
        assert!(prefer.contains("IdType=\"ImmutableId\""), "{prefer}");
        let call = format!("{} {}", req.method, req.url.path());
        let fault = {
            let mut s = self.state();
            s.calls.push(call.clone());
            let hit = s.faults.iter().position(|f| call.contains(&f.0));
            hit.map(|i| s.faults.remove(i))
        };
        match fault {
            Some((_, status, carried_out)) => {
                if carried_out {
                    self.answer(req);
                }
                ResponseTemplate::new(status)
                    .insert_header("Retry-After", "0")
                    .set_body_json(json!({ "error": { "code": "Made", "message": "up" } }))
            }
            None => self.answer(req),
        }
    }
}

struct Env {
    server: Server,
    _http: MockServer,
    dir: tempfile::TempDir,
    mailbox: Arc<Mailbox>,
    svc: MailService<GraphSession>,
}

fn open(http: &MockServer, dir: &tempfile::TempDir) -> (Arc<Mailbox>, MailService<GraphSession>) {
    let client = OAuthClient::microsoft("app-id", None)
        .unwrap()
        .with_token_uri(&format!("{}/token", http.uri()));
    let secrets = MemoryStore::default();
    secrets
        .set(&format!("microsoft_refresh_token:{ME}"), "r")
        .unwrap();
    let tokens = Arc::new(TokenManager::new(client, Arc::new(secrets), ME));
    let base = format!("{}/v1.0", http.uri());
    let mailbox = Mailbox::open_at(&base, dir.path(), tokens).unwrap();
    let shared = mailbox.clone();
    let svc = MailService::with_connector(dir.path(), ME, move || {
        GraphSession::connect(shared.clone())
    })
    .unwrap()
    .with_smtp(Arc::new(GraphSender::new(mailbox.clone())));
    (mailbox, svc)
}

async fn env() -> Env {
    let http = MockServer::start().await;
    let server = Server::default();
    {
        let mut s = server.state();
        for name in [
            "inbox",
            "drafts",
            "sentitems",
            "deleteditems",
            "junkemail",
            "outbox",
        ] {
            let folder = (name.to_uppercase(), "root".to_owned());
            s.folders.insert(name.into(), folder);
        }
        let mut folder = |id: &str, name: &str, parent: &str| {
            s.folders.insert(id.into(), (name.into(), parent.into()));
        };
        folder("archive", "Archive", "root");
        folder("projects", "Projects", "root");
        folder("alpha", "Alpha", "projects");
        folder("oldbin", "Old", "deleteditems");
    }
    let token = json!({ "access_token": "a", "expires_in": 3600, "refresh_token": "r" });
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(token))
        .mount(&http)
        .await;
    Mock::given(any())
        .respond_with(server.clone())
        .with_priority(9)
        .mount(&http)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let (mailbox, svc) = open(&http, &dir);
    Env {
        server,
        _http: http,
        dir,
        mailbox,
        svc,
    }
}

impl Env {
    fn mail(&self, folder: &str, subject: &str) -> String {
        let raw =
            format!("From: anna@example.com\r\nSubject: {subject}\r\n\r\nAbout {subject}\r\n");
        self.server
            .state()
            .add(folder, json!({ "subject": subject }), &raw)
    }

    async fn sync(&self) {
        self.svc.sync_once().await.unwrap();
    }

    fn list(&self, view: View) -> Vec<ThreadSummary> {
        self.svc.list_threads(view, None, 50).unwrap()
    }

    fn subjects(&self, view: View) -> Vec<String> {
        self.list(view).into_iter().map(|t| t.subject).collect()
    }

    fn inbox(&self) -> Vec<String> {
        self.subjects(View::Inbox(Category::Primary))
    }

    fn act(&self, subject: &str, view: View, scope: Scope, action: Action) {
        let threads = self.list(view);
        let t = threads.iter().find(|t| t.subject == subject).unwrap();
        self.svc.act(t.thrid, scope, action).unwrap();
    }

    fn folder_of(&self, id: &str) -> String {
        self.server.state().messages[id].folder.clone()
    }

    fn fault(&self, call: &str, status: u16, carried_out: bool) {
        let fault = (call.to_owned(), status, carried_out);
        self.server.state().faults.push(fault);
    }

    async fn session(&self) -> GraphSession {
        GraphSession::connect(self.mailbox.clone()).await.unwrap()
    }

    /// Both ways of the draft sync, as in a pass of the scheduler.
    async fn sync_drafts(&self) {
        let mut store = Store::open(&self.svc.db_path()).unwrap();
        let blobs = BlobStore::new(self.dir.path().join("blobs"));
        let (mut conn, acct) = (self.session().await, self.svc.account());
        incremental::shallow(&mut conn, &mut store, acct)
            .await
            .unwrap();
        for _ in 0..2 {
            drafts::pull(&mut conn, &mut store, &blobs, acct, ME, LATER)
                .await
                .unwrap();
            drafts::push(&mut conn, &mut store, &blobs, acct, ME, LATER)
                .await
                .unwrap();
            drafts::empty_trash_list(&mut conn, &mut store, acct, LATER)
                .await
                .unwrap();
            incremental::shallow(&mut conn, &mut store, acct)
                .await
                .unwrap();
        }
    }

    fn queue(&self, subject: &str, bcc: &[&str]) {
        let draft = Draft {
            to: vec!["Berta <Berta@example.com>".into()],
            bcc: bcc.iter().map(|b| (*b).to_owned()).collect(),
            subject: subject.into(),
            html: "<p>Hello</p>".into(),
            ..Default::default()
        };
        let saved = self.svc.save_draft(draft).unwrap();
        self.svc.send(saved.id, saved.rev, false, 0).unwrap();
    }

    async fn send(&self, now: i64) -> u32 {
        self.svc.send_due(now).await.unwrap()
    }
}

#[tokio::test]
async fn folders_become_the_views_of_the_app() {
    let e = env().await;
    for n in 1..=5 {
        e.mail("inbox", &format!("in {n}"));
    }
    e.mail("alpha", "project");
    e.mail("sentitems", "sent");
    e.mail("junkemail", "junk");
    e.mail("deleteditems", "deleted");
    e.mail("oldbin", "deleted with its folder");
    e.mail("outbox", "on its way");
    let star = e.mail("archive", "star");
    {
        let mut s = e.server.state();
        let star = s.messages.get_mut(&star).unwrap();
        let flag = json!({ "flagStatus": "flagged" });
        star.json.insert("flag".into(), flag);
    }
    e.sync().await;

    assert_eq!(e.inbox(), ["in 5", "in 4", "in 3", "in 2", "in 1"]);
    assert_eq!(e.subjects(View::Sent), ["sent"]);
    assert_eq!(e.subjects(View::Spam), ["junk"]);
    assert_eq!(
        e.subjects(View::Trash),
        ["deleted with its folder", "deleted"]
    );
    assert_eq!(e.subjects(View::Starred), ["star"]);
    assert_eq!(e.subjects(View::All).len(), 8);
    let t = &e.list(View::Inbox(Category::Primary))[0];
    let m = &e.svc.get_thread(t.thrid).unwrap().messages[0];
    assert_eq!(m.from.address.as_deref(), Some("anna@example.com"));
    let body = e.svc.get_message_body(m.gm_msgid).await.unwrap();
    assert!(body.text.unwrap().contains("About in 5"));
}

#[tokio::test]
async fn changes_made_elsewhere_arrive() {
    let e = env().await;
    let read = e.mail("inbox", "read");
    let moved = e.mail("inbox", "moved");
    let gone = e.mail("inbox", "gone");
    e.sync().await;
    let before = e.list(View::All);
    {
        let mut s = e.server.state();
        let m = s.messages.get_mut(&read).unwrap();
        m.json.insert("isRead".into(), true.into());
        s.touch(&read);
        s.place(&moved, "deleteditems");
        s.remove(&gone);
    }
    e.mail("inbox", "new");
    e.sync().await;
    assert_eq!(e.inbox(), ["new", "read"]);
    assert_eq!(e.list(View::Inbox(Category::Primary))[1].unread_count, 0);
    assert_eq!(e.subjects(View::Trash), ["moved"]);
    let id = |list: &[ThreadSummary], s: &str| list.iter().find(|t| t.subject == s).unwrap().thrid;
    assert_eq!(
        id(&before, "moved"),
        id(&e.list(View::Trash), "moved"),
        "a move does not make another mail of it"
    );

    // Microsoft forgets old lists; then all is read again, and nothing that
    // went away meanwhile stays.
    let gone = e.mail("inbox", "gone too");
    e.sync().await;
    {
        let mut s = e.server.state();
        s.remove(&gone);
        s.oldest = s.log.len();
    }
    e.sync().await;
    assert_eq!(e.inbox(), ["new", "read"]);
}

#[tokio::test]
async fn a_lost_mirror_changes_nothing() {
    let mut e = env().await;
    e.mail("inbox", "one");
    e.mail("inbox", "two");
    e.sync().await;
    let t = e.list(View::All)[0].clone();
    let m = e.svc.get_thread(t.thrid).unwrap().messages[0].gm_msgid;
    e.svc.get_message_body(m).await.unwrap();

    for file in ["microsoft.db", "microsoft.db-wal", "microsoft.db-shm"] {
        let _ = std::fs::remove_file(e.dir.path().join(file));
    }
    (e.mailbox, e.svc) = open(&e._http, &e.dir);
    e.sync().await;
    let list = e.list(View::All);
    assert_eq!(
        (list.len(), list[0].thrid, &list[0].subject),
        (2, t.thrid, &t.subject)
    );
    let body = e.svc.cached_body(m).unwrap().unwrap();
    assert!(body.text.unwrap().contains(&t.subject));
}

#[tokio::test]
async fn actions_reach_the_server_and_can_be_taken_back() {
    let e = env().await;
    let inbox = View::Inbox(Category::Primary);
    let a = e.mail("inbox", "a");
    let b = e.mail("inbox", "b");
    let c = e.mail("alpha", "c");
    e.sync().await;

    e.act("a", inbox.clone(), Scope::Mail, Action::Archive);
    e.act("b", inbox.clone(), Scope::Mail, Action::Trash);
    e.act("c", View::All, Scope::Mail, Action::Star);
    e.act("c", View::All, Scope::Mail, Action::MarkRead);
    e.sync().await;
    assert_eq!(e.folder_of(&a), "archive");
    assert_eq!(e.folder_of(&b), "deleteditems");
    {
        let s = e.server.state();
        assert_eq!(s.messages[&c].json["isRead"], true);
        assert_eq!(s.messages[&c].json["flag"]["flagStatus"], "flagged");
    }
    assert!(e.inbox().is_empty());
    assert_eq!(e.subjects(View::Starred), ["c"]);

    e.act("b", View::Trash, Scope::Trash, Action::Restore);
    e.sync().await;
    assert_eq!(e.folder_of(&b), "inbox");
    assert_eq!(e.inbox(), ["b"]);

    // Undo puts a mail back into the folder it came from.
    let t = e.list(View::Starred)[0].thrid;
    let undo = e.svc.act(t, Scope::Mail, Action::Trash).unwrap();
    e.sync().await;
    assert_eq!(e.folder_of(&c), "deleteditems");
    e.svc.undo(undo).unwrap();
    e.sync().await;
    assert_eq!(e.folder_of(&c), "alpha");

    e.act("b", inbox.clone(), Scope::Mail, Action::Trash);
    e.sync().await;
    e.act("b", View::Trash, Scope::Trash, Action::DeleteForever);
    e.sync().await;
    assert!(!e.server.state().messages.contains_key(&b));
    let h = e.svc.health().unwrap();
    assert_eq!((h.pending_ops, h.failed_ops), (0, 0));
}

#[tokio::test]
async fn a_refused_action_is_put_back() {
    let e = env().await;
    let inbox = View::Inbox(Category::Primary);
    let a = e.mail("inbox", "a");
    e.sync().await;
    e.act("a", inbox.clone(), Scope::Mail, Action::Archive);
    e.fault("/move", 403, false);
    e.sync().await;
    assert_eq!(e.folder_of(&a), "inbox");
    assert_eq!(e.inbox(), ["a"]);
    assert_eq!(e.svc.health().unwrap().failed_ops, 1);

    // A mail that went away meanwhile.
    e.act("a", inbox.clone(), Scope::Mail, Action::Archive);
    e.server.state().remove(&a);
    e.sync().await;
    assert!(e.list(View::All).is_empty());
}

#[tokio::test]
async fn a_mail_goes_out_once_with_its_hidden_recipients() {
    let e = env().await;
    e.sync().await;
    e.queue("hello", &["hidden@example.com"]);
    assert_eq!(e.send(LATER).await, 1);
    let to = ["Berta@example.com", "hidden@example.com"];
    assert_eq!(e.server.state().sent, [to]);
    e.sync().await;
    assert_eq!(e.subjects(View::Sent), ["hello"]);
    assert!(e.svc.list_drafts().unwrap().is_empty());
    assert_eq!(e.send(LATER * 2).await, 0);
}

/// Every place where the connection can break.
#[tokio::test]
async fn a_broken_connection_sends_nothing_twice() {
    for (call, status, carried_out) in [
        ("POST /v1.0/me/messages", 502, false),
        ("POST /v1.0/me/messages", 502, true),
        ("/send", 502, false),
        ("/send", 502, true),
        ("/send", 429, false),
        ("/send", 503, true),
    ] {
        let e = env().await;
        e.sync().await;
        e.queue("hello", &[]);
        e.fault(call, status, carried_out);
        // Tries to send first. The drafts of the user do not show the mail
        // that is on its way.
        e.sync().await;
        assert_eq!(e.svc.list_drafts().unwrap().len(), 0, "{call} {status}");
        e.send(LATER).await;
        assert_eq!(e.send(LATER * 2).await, 0);
        let s = e.server.state();
        assert_eq!(s.sent.len(), 1, "{call} {status} {carried_out}");
        assert_eq!(s.messages.len(), 1, "no draft is left behind");
    }
}

#[tokio::test]
async fn a_refused_mail_leaves_no_draft_behind() {
    let e = env().await;
    e.sync().await;
    let raw = b"Message-ID: <x@company.example>\r\nTo: b@example.com\r\nSubject: s\r\n\r\nx\r\n";
    let to = ["b@example.com".to_owned()];
    let sender = GraphSender::new(e.mailbox.clone());
    e.fault("/send", 403, false);
    let r = sender.send(ME, &to, raw).await;
    assert!(matches!(r, Err(SmtpError::Permanent(_))), "{r:?}");
    assert!(e.server.state().messages.is_empty());

    let large = vec![b'x'; 3_000_000];
    let r = sender.send(ME, &to, &large).await;
    assert!(matches!(r, Err(SmtpError::Permanent(_))), "{r:?}");
    assert!(e.server.state().sent.is_empty());
}

#[tokio::test]
async fn drafts_go_both_ways() {
    for own_ids in [false, true] {
        let e = env().await;
        e.server.state().own_ids = own_ids;
        e.sync().await;
        let draft = Draft {
            to: vec!["berta@example.com".into()],
            subject: "plan".into(),
            html: "<p>first</p>".into(),
            ..Default::default()
        };
        let saved = e.svc.save_draft(draft).unwrap();
        e.sync_drafts().await;
        let id = {
            let s = e.server.state();
            assert_eq!(s.messages.len(), 1);
            s.messages.keys().next().unwrap().clone()
        };
        assert!(e.svc.draft_sync(saved.id).unwrap().synced);

        // Outlook changes a draft in place.
        {
            let mut s = e.server.state();
            let m = s.messages.get_mut(&id).unwrap();
            let raw = String::from_utf8(m.raw.clone()).unwrap();
            m.raw = raw.replace("first", "second").into_bytes();
            s.touch(&id);
        }
        e.sync_drafts().await;
        let drafts = e.svc.list_drafts().unwrap();
        assert_eq!(drafts.len(), 1);
        assert!(drafts[0].html.contains("second"), "{}", drafts[0].html);

        // Sent from Outlook: it is no draft here any more.
        {
            let mut s = e.server.state();
            let m = s.messages.get_mut(&id).unwrap();
            m.json.insert("isDraft".into(), false.into());
            s.place(&id, "sentitems");
        }
        e.sync_drafts().await;
        assert!(e.svc.list_drafts().unwrap().is_empty());
        assert_eq!(e.subjects(View::Sent), ["plan"]);
    }
}

#[tokio::test]
async fn a_draft_changed_in_outlook_is_not_sent_as_it_was() {
    let e = env().await;
    e.sync().await;
    let draft = Draft {
        to: vec!["berta@example.com".into()],
        subject: "plan".into(),
        html: "<p>first</p>".into(),
        ..Default::default()
    };
    let saved = e.svc.save_draft(draft).unwrap();
    e.sync_drafts().await;
    let rev = e.svc.get_draft(saved.id).unwrap().unwrap().rev;
    e.svc.send(saved.id, rev, false, 0).unwrap();
    {
        let mut s = e.server.state();
        let id = s.messages.keys().next().unwrap().clone();
        let m = s.messages.get_mut(&id).unwrap();
        m.raw = String::from_utf8(m.raw.clone())
            .unwrap()
            .replace("first", "second")
            .into_bytes();
        s.touch(&id);
    }
    assert_eq!(e.send(LATER).await, 0);
    assert!(e.server.state().sent.is_empty());
    assert_eq!(e.svc.list_drafts().unwrap().len(), 1);
}

#[tokio::test]
async fn waiting_ends_with_new_mail() {
    let e = env().await;
    e.mail("inbox", "one");
    e.sync().await;
    let mut conn = e.session().await;
    conn.select(SpecialUse::All).await.unwrap();
    let quiet = conn.idle_wait(Duration::from_millis(100)).await.unwrap();
    assert_eq!(quiet, IdleOutcome::Timeout);
    e.mail("inbox", "two");
    let news = conn.idle_wait(Duration::from_secs(30)).await.unwrap();
    assert_eq!(news, IdleOutcome::Changed);
    e.sync().await;
    assert_eq!(e.inbox(), ["two", "one"]);
}

#[tokio::test]
async fn the_server_searches_and_slows_us_down() {
    let e = env().await;
    e.mail("inbox", "invoice");
    e.mail("inbox", "other");
    e.fault("messages/delta", 429, false);
    e.fault("mailFolders/inbox", 401, false);
    e.sync().await;
    let hits = e.svc.search_server("invoice", 10, &[]).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        e.svc
            .search_server("label:x", 10, &[])
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_token_goes_to_no_other_server() {
    let e = env().await;
    let other = MockServer::start().await;
    let link = format!("{}/v1.0/me/x", other.uri());
    let page = json!({ "value": [], "@odata.nextLink": link });
    Mock::given(path("/v1.0/me/mailFolders/delta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .with_priority(1)
        .mount(&e._http)
        .await;
    assert!(e.svc.sync_once().await.is_err());
    assert!(other.received_requests().await.unwrap().is_empty());
}
