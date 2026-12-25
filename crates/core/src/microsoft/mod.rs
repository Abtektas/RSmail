//! Microsoft 365 over Microsoft Graph, in the shape the sync engine knows.
//!
//! Graph has folders where Gmail has labels, long ids where IMAP has numbers,
//! and one list of changes for each folder. [`mirror`] keeps what those lists
//! say and answers from it as Gmail over IMAP would: All Mail, Spam and
//! Trash, with `\Inbox`, `\Sent`, `\Draft` and `\Starred` made from the
//! folder and the flag. Archiving is a move to the Archive folder. So sync,
//! actions and drafts work as they do for Gmail.

mod http;
mod mirror;
mod send;

use crate::auth::TokenManager;
use crate::gmail::{FlagUpdate, Idle, IdleOutcome, ImapOps, SelectInfo, SpecialUse};
use crate::store::{Flags, MessageMeta};
use crate::sync::unix_now;
use crate::{CoreError, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::{Body, Graph, Reply};
use mirror::{By, FIELDS, Item, Mirror, WELL_KNOWN, bare_id};
use reqwest::Method;
use serde_json::{Value, json};
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::time::Instant;

pub use send::GraphSender;

/// The file of the mirror, beside `mail.db`.
const MIRROR_FILE: &str = "microsoft.db";
/// How long the lists of changes count as new. A pass of the sync selects the
/// folders several times.
const FRESH: Duration = Duration::from_secs(20);
/// How often the Inbox is looked at between two passes: Graph has no way to
/// tell a desktop app about new mail.
const POLL: Duration = Duration::from_secs(20);
/// Graph takes 4 MB in one request, and base64 makes a mail a third longer.
/// The limit is on the safe side of both readings of "MB".
const MAX_MIME: usize = 2_900_000;
/// A mail that did not go out in this time is not tried with the same draft.
const ABANDONED_SECS: i64 = 24 * 3600;
/// Most hits of a search on the server.
const HITS: &str = "50";
const TOO_LARGE: &str = "larger than the 3 MB that Microsoft 365 takes from this app";

/// One Microsoft 365 mailbox. The sessions and the sender share it.
pub struct Mailbox {
    graph: Graph,
    mirror: Mutex<Mirror>,
    /// Held while changes are read or made, so that an answer from before a
    /// change is not stored after it. Holds when the lists were last read.
    round: tokio::sync::Mutex<Option<Instant>>,
    fresh: Duration,
    poll: Duration,
}

impl Mailbox {
    /// `folder` is that of the account.
    pub fn open(folder: &Path, tokens: Arc<TokenManager>) -> Result<Arc<Self>> {
        Self::at(http::GRAPH, folder, tokens, FRESH, POLL)
    }

    /// Asks a test server, and reads the changes at every select.
    #[cfg(any(test, feature = "testing"))]
    pub fn open_at(base: &str, folder: &Path, tokens: Arc<TokenManager>) -> Result<Arc<Self>> {
        let poll = Duration::from_millis(20);
        Self::at(base, folder, tokens, Duration::ZERO, poll)
    }

    fn at(
        base: &str,
        folder: &Path,
        tokens: Arc<TokenManager>,
        fresh: Duration,
        poll: Duration,
    ) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            graph: Graph::new(base, tokens)?,
            mirror: Mutex::new(Mirror::open(&folder.join(MIRROR_FILE))?),
            round: tokio::sync::Mutex::new(None),
            fresh,
            poll,
        }))
    }

    fn mirror(&self) -> MutexGuard<'_, Mirror> {
        self.mirror.lock().expect("mirror lock")
    }

    // ---- Reading changes ----

    /// Reads every list of changes, unless that was done after `since` or a
    /// moment ago.
    async fn catch_up(&self, since: Instant) -> Result<()> {
        let mut last = self.round.lock().await;
        if last.is_some_and(|at| at > since && at.elapsed() < self.fresh) {
            return Ok(());
        }
        self.remove_abandoned().await?;
        self.read_all().await?;
        // A message that moved leaves one list and enters another. If it is
        // in none now, that may be because it moved in between.
        let missing = self.mirror().missing()?;
        if !missing.is_empty() {
            self.read_all().await?;
            self.mirror().drop_missing(&missing)?;
        }
        self.mirror().make_ready()?;
        *last = Some(Instant::now());
        Ok(())
    }

    async fn read_all(&self) -> Result<()> {
        self.read_folders().await?;
        let folders = self.mirror().folders()?;
        for (id, link) in folders {
            self.read_folder(&id, link).await?;
        }
        Ok(())
    }

    async fn read_folders(&self) -> Result<()> {
        for name in WELL_KNOWN {
            if self.mirror().well_known(name)?.is_none() {
                self.find_well_known(name).await?;
            }
        }
        let first = || {
            let select = [("$select", "displayName,parentFolderId")];
            self.graph.url(&["mailFolders", "delta"], &select)
        };
        let known = self.mirror().state("folders_link")?;
        let mut url = match &known {
            Some(link) => self.graph.link(link)?,
            None => first(),
        };
        let mut restarted = false;
        loop {
            let reply = self.graph.get(url).await?;
            if reply.delta_lost() && !restarted {
                restarted = true;
                url = first();
                continue;
            }
            let page = Page::read(reply)?;
            self.mirror().put_folders(&page.items)?;
            if page.last {
                return self.mirror().set_state("folders_link", &page.link);
            }
            url = self.graph.link(&page.link)?;
        }
    }

    async fn find_well_known(&self, name: &str) -> Result<Option<String>> {
        let url = self.graph.url(&["mailFolders", name], &[("$select", "id")]);
        match self.graph.get(url).await?.json() {
            Ok(v) => {
                let id = text(&v, "id")?;
                self.mirror().set_state(&format!("folder:{name}"), id)?;
                Ok(Some(id.to_owned()))
            }
            // Not every mailbox has each of them.
            Err(CoreError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Reads what changed in one folder. Each page is stored with the link to
    /// the next, so a long first list goes on where it stopped.
    async fn read_folder(&self, id: &str, link: Option<String>) -> Result<()> {
        let first = || {
            let query = [("$select", FIELDS), ("$orderby", "receivedDateTime desc")];
            self.graph
                .url(&["mailFolders", id, "messages", "delta"], &query)
        };
        let mut url = match &link {
            Some(link) => self.graph.link(link)?,
            None => first(),
        };
        let mut restarted = false;
        loop {
            let reply = self.graph.get(url).await?;
            if reply.delta_lost() && !restarted {
                restarted = true;
                self.mirror().restart_folder(id)?;
                url = first();
                continue;
            }
            let page = match Page::read(reply) {
                // The folder went away; its list says so next time.
                Err(CoreError::NotFound) => return Ok(()),
                page => page?,
            };
            let unclear = self.mirror().put_page(id, &page.items, &page.link)?;
            for message in unclear {
                self.read_message(&message, id).await?;
            }
            if page.last {
                return Ok(());
            }
            url = self.graph.link(&page.link)?;
        }
    }

    /// Asks for one message. `folder` is where it was last. `false` if it is
    /// gone.
    async fn read_message(&self, id: &str, folder: &str) -> Result<bool> {
        let url = self.graph.url(&["messages", id], &[("$select", FIELDS)]);
        match self.graph.get(url).await?.json() {
            Ok(m) => {
                self.keep(&m, folder)?;
                Ok(true)
            }
            Err(CoreError::NotFound) => {
                self.mirror().remove(id)?;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Stores a message that Graph told us about by itself.
    fn keep(&self, message: &Value, folder: &str) -> Result<()> {
        let mut mirror = self.mirror();
        let folder = match message["parentFolderId"].as_str() {
            Some(f) if mirror.has_folder(f)? => f,
            _ => folder,
        };
        mirror.put(folder, message, By::Server).map(drop)
    }

    /// Looks at the folders where new mail and drafts turn up. Returns
    /// whether anything changed.
    async fn look(&self) -> Result<bool> {
        let _round = self.round.lock().await;
        if !self.mirror().ready()? {
            return Ok(false);
        }
        let before = self.mirror().modseq()?;
        for name in ["inbox", "drafts"] {
            let (id, folders) = {
                let mirror = self.mirror();
                (mirror.well_known(name)?, mirror.folders()?)
            };
            if let Some((id, link)) = folders.into_iter().find(|f| Some(&f.0) == id.as_ref()) {
                self.read_folder(&id, link).await?;
            }
        }
        let mirror = self.mirror();
        Ok(mirror.modseq()? != before || !mirror.missing()?.is_empty())
    }

    // ---- Changes ----

    /// Changes one message. `false` if Microsoft does not have it.
    async fn patch(&self, item: &Item, change: Value) -> Result<bool> {
        let url = self.graph.url(&["messages", &item.graph_id], &[]);
        let reply = self
            .graph
            .send(Method::PATCH, url, Body::Json(change.clone()))
            .await?;
        self.keep_own(reply, &item.graph_id, &item.folder, change)
    }

    async fn move_to(&self, item: &Item, folder: &str) -> Result<bool> {
        let url = self.graph.url(&["messages", &item.graph_id, "move"], &[]);
        let body = Body::Json(json!({ "destinationId": folder }));
        let reply = self.graph.send(Method::POST, url, body).await?;
        self.keep_own(reply, &item.graph_id, folder, json!({}))
    }

    /// Stores the answer to a change that this app made.
    fn keep_own(&self, reply: Reply, id: &str, folder: &str, change: Value) -> Result<bool> {
        let mut message = match reply.json() {
            Ok(m) => m,
            Err(CoreError::NotFound) => return Ok(false),
            Err(e) => return Err(e),
        };
        if let (Some(m), Some(change)) = (message.as_object_mut(), change.as_object()) {
            m.extend(change.clone());
            m.insert("id".into(), id.into());
        }
        self.mirror().put(folder, &message, By::Us)?;
        Ok(true)
    }

    /// The folder for archived mail; made if the mailbox has none.
    async fn archive(&self) -> Result<String> {
        if let Some(id) = self.mirror().well_known("archive")? {
            return Ok(id);
        }
        if let Some(id) = self.find_well_known("archive").await? {
            return Ok(id);
        }
        let url = self.graph.url(&["mailFolders"], &[]);
        let body = Body::Json(json!({ "displayName": "Archive" }));
        let made = self.graph.send(Method::POST, url, body).await?.json()?;
        let id = text(&made, "id")?.to_owned();
        let mut mirror = self.mirror();
        mirror.set_state("folder:archive", &id)?;
        mirror.put_folders(&[made])?;
        Ok(id)
    }

    fn known(&self, name: &str) -> Result<String> {
        self.mirror().well_known(name)?.ok_or(CoreError::NotFound)
    }

    /// Where a message goes that leaves Trash or Spam: back, if we know from
    /// where. Else a draft and a sent mail go where they belong and the rest to
    /// the archive, from which the caller takes what belongs in the Inbox.
    async fn way_back(&self, item: &Item) -> Result<String> {
        if let Some(previous) = &item.previous
            && self.mirror().has_folder(previous)?
        {
            return Ok(previous.clone());
        }
        if mirror::is_draft(&item.json) {
            return self.known("drafts");
        }
        if item.json["from"]["emailAddress"]["address"]
            .as_str()
            .is_some_and(|a| a.eq_ignore_ascii_case(self.graph.email()))
        {
            return self.known("sentitems");
        }
        self.archive().await
    }

    // ---- Drafts ----

    /// Makes a draft of a whole mail. Returns it as Graph describes it.
    async fn create(&self, raw: &[u8]) -> Result<Value> {
        let url = self.graph.url(&["messages"], &[]);
        let body = Body::Mime(STANDARD.encode(raw));
        self.graph.send(Method::POST, url, body).await?.json()
    }

    /// Asks Microsoft for messages by their Message-ID.
    async fn find_mid(&self, mid: &str) -> Result<Vec<Value>> {
        let filter = format!("internetMessageId eq '<{}>'", mid.replace('\'', "''"));
        let query = [("$filter", filter.as_str()), ("$select", FIELDS)];
        let url = self.graph.url(&["messages"], &query);
        Ok(Page::read(self.graph.get(url).await?)?.items)
    }

    /// The draft of a mail that was never sent, for example because the user
    /// stopped it, is removed.
    async fn remove_abandoned(&self) -> Result<()> {
        let old = self.mirror().abandoned_sends(unix_now() - ABANDONED_SECS)?;
        for (mid, id) in old {
            if let Some(id) = id
                && let Some(state) = self.draft_state(&id).await?
                && state
            {
                self.delete(&id).await?;
            }
            self.mirror().forget_send(&mid)?;
        }
        Ok(())
    }

    /// Whether message `id` is still a draft; `None` if it is not there.
    async fn draft_state(&self, id: &str) -> Result<Option<bool>> {
        let url = self.graph.url(&["messages", id], &[("$select", "isDraft")]);
        match self.graph.get(url).await?.json() {
            Ok(m) => Ok(Some(m["isDraft"].as_bool().unwrap_or(false))),
            Err(CoreError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Exchange keeps a deleted message for some days where only an
    /// administrator, or the user in Outlook, gets it back.
    async fn delete(&self, id: &str) -> Result<()> {
        let url = self.graph.url(&["messages", id], &[]);
        match self.graph.send(Method::DELETE, url, Body::None).await?.ok() {
            Ok(_) | Err(CoreError::NotFound) => self.mirror().remove(id),
            Err(e) => Err(e),
        }
    }

    /// Whether the mail with this Message-ID went out.
    async fn was_sent(&self, mid: &str) -> Result<bool> {
        let known = self.mirror().send(mid)?;
        Ok(match known {
            Some(s) if s.sent => true,
            Some(mirror::Send {
                graph_id: Some(id), ..
            }) => self.draft_state(&id).await? == Some(false),
            _ => false,
        })
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .ok_or_else(|| CoreError::Imap(format!("Microsoft Graph: no {key}")))
}

/// A page of a list, and the link to go on with.
struct Page {
    items: Vec<Value>,
    link: String,
    /// `link` is for the next look, not for the next page.
    last: bool,
}

impl Page {
    fn read(reply: Reply) -> Result<Self> {
        let mut v = reply.json()?;
        let mut link = |key: &str| match v[key].take() {
            Value::String(s) => Some(s),
            _ => None,
        };
        let next = link("@odata.nextLink");
        let delta = link("@odata.deltaLink");
        let Value::Array(items) = v["value"].take() else {
            return Err(CoreError::Imap("Microsoft Graph: no list".into()));
        };
        Ok(Self {
            items,
            last: next.is_none(),
            link: next.or(delta).unwrap_or_default(),
        })
    }
}

/// One user of a [`Mailbox`], as an IMAP connection is one.
pub struct GraphSession {
    mailbox: Arc<Mailbox>,
    selected: SpecialUse,
    opened: Instant,
}

impl GraphSession {
    pub async fn connect(mailbox: Arc<Mailbox>) -> Result<Self> {
        let opened = Instant::now();
        mailbox.graph.check_sign_in().await?;
        Ok(Self {
            mailbox,
            selected: SpecialUse::All,
            opened,
        })
    }

    /// The messages with these numbers that are still there.
    fn items(&self, uids: &[u32]) -> Result<Vec<(u32, Item)>> {
        let mirror = self.mailbox.mirror();
        let mut out = Vec::new();
        for uid in uids {
            if let Some(item) = mirror.by_uid(self.selected, *uid)? {
                out.push((*uid, item));
            }
        }
        Ok(out)
    }

    /// Lets Exchange search, and returns what is in the selected folder.
    async fn search(&self, query: &str) -> Result<Vec<u32>> {
        let Some(query) = kql(query) else {
            return Ok(Vec::new());
        };
        let search = format!("\"{}\"", query.replace('\\', "\\\\").replace('"', "\\\""));
        let query = [
            ("$search", search.as_str()),
            ("$select", "id"),
            ("$top", HITS),
        ];
        let mailbox = &self.mailbox;
        let url = mailbox.graph.url(&["messages"], &query);
        let page = Page::read(mailbox.graph.get(url).await?)?;
        let mirror = mailbox.mirror();
        let mut uids = Vec::new();
        for hit in &page.items {
            // One that is not listed yet comes with the next sync.
            if let Some(item) = mirror.by_graph_id(text(hit, "id")?)?
                && let Some(uid) = item.uid
                && mirror
                    .by_uid(self.selected, uid)?
                    .is_some_and(|i| i.graph_id == item.graph_id)
            {
                uids.push(uid);
            }
        }
        uids.sort_unstable();
        Ok(uids)
    }
}

/// A Gmail search in the words of Exchange. `None` if it asks for something
/// that Exchange has no word for: the search of the local mail knows more.
fn kql(query: &str) -> Option<String> {
    let mut words = Vec::new();
    for word in query.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        let date = |d: &str| d.replace('/', "-");
        words.push(match lower.split_once(':') {
            None => word.to_owned(),
            Some(("from" | "to" | "cc" | "bcc" | "subject", _)) => word.to_owned(),
            Some(("filename", name)) => format!("attachment:{name}"),
            Some(("has", "attachment")) => "hasAttachments:true".to_owned(),
            Some(("after" | "newer", d)) => format!("received>={}", date(d)),
            Some(("before" | "older", d)) => format!("received<{}", date(d)),
            Some(_) => return None,
        });
    }
    (!words.is_empty()).then(|| words.join(" "))
}

impl ImapOps for GraphSession {
    async fn select(&mut self, folder: SpecialUse) -> Result<SelectInfo> {
        self.mailbox.catch_up(self.opened).await?;
        self.selected = folder;
        self.mailbox.mirror().select(folder)
    }

    async fn fetch_meta(&mut self, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        self.mailbox.mirror().metas(self.selected, uids)
    }

    async fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        let mirror = self.mailbox.mirror();
        mirror.changed(self.selected, since_modseq, uids)
    }

    async fn search_all_uids(&mut self) -> Result<Vec<u32>> {
        self.mailbox.mirror().all_uids(self.selected)
    }

    async fn search_raw(&mut self, query: &str) -> Result<Vec<u32>> {
        // Three searches come from the app, not from the user.
        if query.starts_with("category:") {
            return Ok(Vec::new()); // Exchange sorts mail in another way.
        }
        if query == "has:attachment" {
            return self.mailbox.mirror().uids_with_attachments(self.selected);
        }
        if let Some(mid) = query.strip_prefix("rfc822msgid:") {
            // "Did it go out?" Its number in the list may come later.
            return Ok(match self.mailbox.was_sent(mid).await? {
                true => vec![0],
                false => Vec::new(),
            });
        }
        self.search(query).await
    }

    async fn search_raw_in(&mut self, uids: RangeInclusive<u32>, query: &str) -> Result<Vec<u32>> {
        let mut found = self.search_raw(query).await?;
        found.retain(|u| uids.contains(u));
        Ok(found)
    }

    async fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        let (_, item) = self.items(&[uid])?.pop().ok_or(CoreError::NotFound)?;
        let graph = &self.mailbox.graph;
        let url = graph.url(&["messages", &item.graph_id, "$value"], &[]);
        graph.get_mail(url).await?.ok()
    }

    async fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<Vec<u32>> {
        if labels != ["\\Inbox"] {
            return Err(CoreError::Refused("Microsoft 365 has no labels".into()));
        }
        let _round = self.mailbox.round.lock().await;
        let inbox = self.mailbox.known("inbox")?;
        let own = [
            self.mailbox.known("sentitems")?,
            self.mailbox.known("drafts")?,
        ];
        let mut answered = Vec::new();
        for (uid, item) in self.items(uids)? {
            // A sent mail and a draft have one place. In Gmail they can be in
            // the Inbox too, so the app may ask for it.
            let stays = (item.folder == inbox) == add || (add && own.contains(&item.folder));
            let there = stays || {
                let to = match add {
                    true => inbox.clone(),
                    false => self.mailbox.archive().await?,
                };
                self.mailbox.move_to(&item, &to).await?
            };
            if there {
                answered.push(uid);
            }
        }
        Ok(answered)
    }

    async fn store_flags(&mut self, uids: &[u32], add: bool, flags: Flags) -> Result<Vec<u32>> {
        let change = match flags {
            Flags::SEEN => json!({ "isRead": add }),
            Flags::FLAGGED => {
                json!({ "flag": { "flagStatus": if add { "flagged" } else { "notFlagged" } } })
            }
            _ => return Err(CoreError::Refused("no such flag in Microsoft 365".into())),
        };
        let _round = self.mailbox.round.lock().await;
        let mut answered = Vec::new();
        for (uid, item) in self.items(uids)? {
            if self.mailbox.patch(&item, change.clone()).await? {
                answered.push(uid);
            }
        }
        Ok(answered)
    }

    async fn move_uids(&mut self, uids: &[u32], to: SpecialUse) -> Result<Vec<(u32, u32)>> {
        let _round = self.mailbox.round.lock().await;
        let mut moved = Vec::new();
        for (uid, item) in self.items(uids)? {
            let folder = match to {
                SpecialUse::Trash => self.mailbox.known("deleteditems")?,
                SpecialUse::Junk => self.mailbox.known("junkemail")?,
                SpecialUse::All | SpecialUse::Drafts => self.mailbox.way_back(&item).await?,
            };
            if self.mailbox.move_to(&item, &folder).await?
                && let Some(new) = self.mailbox.mirror().by_graph_id(&item.graph_id)?
                && let Some(new) = new.uid
            {
                moved.push((uid, new));
            }
        }
        Ok(moved)
    }

    async fn expunge_uids(&mut self, uids: &[u32]) -> Result<()> {
        if !matches!(self.selected, SpecialUse::Trash | SpecialUse::Junk) {
            return Err(CoreError::Refused(
                "delete forever only in Trash or Spam".into(),
            ));
        }
        let _round = self.mailbox.round.lock().await;
        for (_, item) in self.items(uids)? {
            self.mailbox.delete(&item.graph_id).await?;
        }
        Ok(())
    }

    /// Asks Microsoft: the callers rely on the answer being current.
    async fn search_msgid(&mut self, gm_msgid: u64) -> Result<Option<u32>> {
        let _round = self.mailbox.round.lock().await;
        let find = || {
            let mirror = self.mailbox.mirror();
            mirror.by_msgid(self.selected, gm_msgid)
        };
        let Some(item) = find()? else {
            return Ok(None);
        };
        let there = self
            .mailbox
            .read_message(&item.graph_id, &item.folder)
            .await?;
        Ok(match there {
            true => find()?.and_then(|i| i.uid),
            false => None,
        })
    }

    async fn search_thrid(&mut self, gm_thrid: u64) -> Result<Vec<u32>> {
        self.mailbox.mirror().thread_uids(self.selected, gm_thrid)
    }

    async fn search_message_id(&mut self, id: &str) -> Result<Vec<u32>> {
        let find = || self.mailbox.mirror().uids_with_mid(self.selected, id);
        let known = find()?;
        if !known.is_empty() {
            return Ok(known);
        }
        let _round = self.mailbox.round.lock().await;
        let drafts = self.mailbox.known("drafts")?;
        for m in self.mailbox.find_mid(id).await? {
            self.mailbox.keep(&m, &drafts)?;
        }
        find()
    }

    async fn append_draft(&mut self, raw: &[u8]) -> Result<()> {
        if raw.len() > MAX_MIME {
            return Err(CoreError::Rejected(TOO_LARGE.into()));
        }
        let _round = self.mailbox.round.lock().await;
        let drafts = self.mailbox.known("drafts")?;
        let made = self.mailbox.create(raw).await?;
        let mut mirror = self.mailbox.mirror();
        mirror.put(&drafts, &made, By::Server)?;
        if let Some(mid) = send::message_id(raw) {
            mirror.set_our_mid(text(&made, "id")?, &mid)?;
        }
        Ok(())
    }
}

impl Idle for GraphSession {
    async fn idle_wait(&mut self, max: Duration) -> Result<IdleOutcome> {
        let end = Instant::now() + max;
        loop {
            tokio::time::sleep_until(end.min(Instant::now() + self.mailbox.poll)).await;
            if Instant::now() >= end {
                return Ok(IdleOutcome::Timeout);
            }
            if self.mailbox.look().await? {
                return Ok(IdleOutcome::Changed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::kql;

    #[test]
    fn a_search_is_put_in_the_words_of_exchange() {
        let same = "from:anna invoice";
        assert_eq!(kql(same).as_deref(), Some(same));
        assert_eq!(
            kql("has:attachment after:2026/01/31").as_deref(),
            Some("hasAttachments:true received>=2026-01-31")
        );
        assert_eq!(kql("label:work"), None);
        assert_eq!(kql("  "), None);
    }
}
