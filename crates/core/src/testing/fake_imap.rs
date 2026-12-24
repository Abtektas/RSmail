//! An in-memory Gmail with call recording and failure injection.
//!
//! Clones share the server state, like two connections to one account;
//! each clone has its own selected folder.

use crate::gmail::{FlagUpdate, Idle, IdleOutcome, ImapOps, SelectInfo, SpecialUse};
use crate::store::{Flags, MessageMeta};
use crate::{CoreError, Result};
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::Notify;

struct Folder {
    uidvalidity: u32,
    msgs: BTreeMap<u32, MessageMeta>,
    uidnext: u32,
}

impl Folder {
    fn new() -> Self {
        Folder {
            uidvalidity: 1,
            msgs: BTreeMap::new(),
            uidnext: 1,
        }
    }
}

#[derive(Default)]
struct Server {
    folders: HashMap<SpecialUse, Folder>,
    modseq: u64,
    categories: HashMap<u32, String>,
    raw: HashMap<u32, Vec<u8>>,
    /// Raw messages by `gm_msgid`: they stay with a message that moves.
    raw_of: HashMap<u64, Vec<u8>>,
    /// Calls that still succeed before one injected failure.
    fail_after: Option<usize>,
    /// Error returned by the next call.
    fail_next: Option<CoreError>,
    /// A change happened that an IDLE has not reported yet.
    pending_change: bool,
    fetch_meta_calls: Vec<(SpecialUse, RangeInclusive<u32>)>,
    fetch_changed_calls: Vec<(SpecialUse, u64, RangeInclusive<u32>)>,
    search_all_calls: usize,
    fetch_raw_calls: Vec<u32>,
    idle_calls: Vec<Duration>,
    /// See [`FakeImap::hang_idle`].
    hang_idle: bool,
    select_calls: Vec<SpecialUse>,
    search_raw_calls: usize,
    /// IDLE does not report changes (to test the other triggers).
    idle_blind: bool,
    /// Answers for `search_raw` queries other than `category:`.
    search_results: HashMap<String, Vec<u32>>,
    /// Time each fetch takes, like a real server.
    fetch_delay: Duration,
    /// Write commands received, e.g. `MOVE All 7->Trash`.
    write_calls: Vec<String>,
    /// See [`FakeImap::lose_append_answer`].
    lose_append_answer: bool,
    /// One injected failure per write command name (`APPEND`, `MOVE`, `STORE_LABELS`,
    /// `STORE_FLAGS`, `EXPUNGE`, `SEARCH_MSGID`).
    command_failures: HashMap<String, CoreError>,
}

impl Server {
    fn all_mut(&mut self, uid: u32) -> &mut MessageMeta {
        self.folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .msgs
            .get_mut(&uid)
            .expect("message exists")
    }

    fn add_to(&mut self, folder: SpecialUse, mut meta: MessageMeta) {
        self.modseq += 1;
        meta.modseq = self.modseq;
        let f = self.folders.get_mut(&folder).expect("known folder");
        f.uidnext = f.uidnext.max(meta.uid + 1);
        f.msgs.insert(meta.uid, meta);
        self.pending_change = true;
    }

    fn remove_from_all(&mut self, gm_msgid: u64) -> Option<MessageMeta> {
        let msgs = &mut self.folders.get_mut(&SpecialUse::All)?.msgs;
        let uid = *msgs.iter().find(|(_, m)| m.gm_msgid == gm_msgid)?.0;
        self.pending_change = true;
        msgs.remove(&uid)
    }

    /// Threads by In-Reply-To, like Gmail, unless `thrid` is given.
    fn add_draft(&mut self, raw: &[u8], thrid: Option<u64>) -> u64 {
        let h = mail_parser::MessageParser::default()
            .parse_headers(raw)
            .expect("a readable draft");
        let all = &self.folders[&SpecialUse::All];
        let gm_msgid = 1_000_000 + self.modseq;
        let in_reply_to = h.in_reply_to().and_then(|l| l.get(0)).map(str::to_owned);
        let parent = all.msgs.values().find(|m| {
            in_reply_to.is_some()
                && m.message_id.as_deref().map(|i| i.trim_matches(['<', '>']))
                    == in_reply_to.as_deref()
        });
        let meta = MessageMeta {
            from_name: None,
            from_email: None,
            gm_msgid,
            gm_thrid: thrid.or(parent.map(|p| p.gm_thrid)).unwrap_or(gm_msgid),
            uid: all.uidnext,
            flags: Flags::SEEN,
            labels: vec!["\\Draft".into()],
            internal_date: self.modseq as i64,
            size: raw.len() as u32,
            modseq: 0,
            subject: h.subject().unwrap_or_default().to_owned(),
            from: String::new(),
            to: vec![],
            cc: vec![],
            message_id: h.message_id().map(str::to_owned),
            in_reply_to,
            references: vec![],
            bodystructure: None,
        };
        self.raw_of.insert(gm_msgid, raw.to_vec());
        self.add_to(SpecialUse::All, meta);
        gm_msgid
    }

    /// Records a write command, then applies the per-command and global
    /// failure injection.
    fn write_tick(&mut self, cmd: &str, call: String) -> Result<()> {
        self.write_calls.push(call);
        if let Some(e) = self.command_failures.remove(cmd) {
            return Err(e);
        }
        self.tick()
    }

    fn tick(&mut self) -> Result<()> {
        if let Some(e) = self.fail_next.take() {
            return Err(e);
        }
        match self.fail_after {
            Some(0) => {
                self.fail_after = None;
                Err(CoreError::Imap("injected failure".into()))
            }
            Some(n) => {
                self.fail_after = Some(n - 1);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

#[derive(Clone)]
pub struct FakeImap {
    server: Arc<Mutex<Server>>,
    changed: Arc<Notify>,
    selected: Option<SpecialUse>,
}

impl Default for FakeImap {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeImap {
    pub fn new() -> Self {
        let server = Server {
            folders: SpecialUse::SYNCED
                .into_iter()
                .map(|f| (f, Folder::new()))
                .collect(),
            modseq: 1,
            ..Default::default()
        };
        FakeImap {
            server: Arc::new(Mutex::new(server)),
            changed: Arc::new(Notify::new()),
            selected: None,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Server> {
        self.server.lock().expect("fake server lock")
    }

    /// Wakes an IDLE waiting on any clone.
    fn changed(&self) {
        self.changed.notify_waiters();
    }

    /// Adds a message to All Mail at `meta.uid`.
    pub fn add(&mut self, meta: MessageMeta) {
        self.add_to(SpecialUse::All, meta);
    }

    pub fn add_to(&mut self, folder: SpecialUse, meta: MessageMeta) {
        self.lock().add_to(folder, meta);
        self.changed();
    }

    /// Replaces the labels of an All Mail message and bumps its MODSEQ.
    pub fn set_labels(&mut self, uid: u32, labels: &[&str]) {
        {
            let mut s = self.lock();
            s.modseq += 1;
            let modseq = s.modseq;
            let m = s.all_mut(uid);
            m.labels = labels.iter().map(|s| s.to_string()).collect();
            m.modseq = modseq;
            s.pending_change = true;
        }
        self.changed();
    }

    /// Changes labels without bumping MODSEQ, as a server bug would.
    pub fn set_labels_silently(&mut self, uid: u32, labels: &[&str]) {
        self.lock().all_mut(uid).labels = labels.iter().map(|s| s.to_string()).collect();
    }

    /// Moves an All Mail message to `folder`, where it gets a new UID.
    pub fn move_to(&mut self, uid: u32, folder: SpecialUse) {
        {
            let mut s = self.lock();
            let mut m = s
                .folders
                .get_mut(&SpecialUse::All)
                .expect("all")
                .msgs
                .remove(&uid)
                .expect("message exists");
            m.uid = s.folders[&folder].uidnext;
            s.add_to(folder, m);
        }
        self.changed();
    }

    /// Reassigns every All Mail UID (`uid + offset`) under a new
    /// UIDVALIDITY.
    pub fn renumber(&mut self, offset: u32, uidvalidity: u32) {
        self.renumber_in(SpecialUse::All, uidvalidity, |uid| uid + offset);
    }

    /// Reassigns every UID of `folder` (`new_uid(old)`) under a new
    /// UIDVALIDITY. `new_uid` may hand an old UID to another message.
    pub fn renumber_in(
        &mut self,
        folder: SpecialUse,
        uidvalidity: u32,
        new_uid: impl Fn(u32) -> u32,
    ) {
        let mut s = self.lock();
        let f = s.folders.get_mut(&folder).expect("known folder");
        let old = std::mem::take(&mut f.msgs);
        for (uid, mut m) in old {
            m.uid = new_uid(uid);
            f.uidnext = f.uidnext.max(m.uid + 1);
            f.msgs.insert(m.uid, m);
        }
        f.uidvalidity = uidvalidity;
    }

    pub fn expunge(&mut self, uid: u32) {
        {
            let mut s = self.lock();
            s.folders
                .get_mut(&SpecialUse::All)
                .expect("all")
                .msgs
                .remove(&uid);
            s.pending_change = true;
        }
        self.changed();
    }

    /// The next `n` calls succeed, the one after fails once.
    pub fn fail_after(&mut self, n: usize) {
        self.lock().fail_after = Some(n);
    }

    /// The next call fails with `e`.
    pub fn fail_with(&mut self, e: CoreError) {
        self.lock().fail_next = Some(e);
    }

    /// The next `cmd` command fails once with `e`. Names: `APPEND`, `MOVE`,
    /// `STORE_LABELS`, `STORE_FLAGS`, `EXPUNGE`, `SEARCH_MSGID`, `SEARCH_RAW`,
    /// `FETCH_RAW`.
    pub fn fail_command(&mut self, cmd: &str, e: CoreError) {
        self.lock().command_failures.insert(cmd.into(), e);
    }

    /// Write commands received, in order: `MOVE All 7->Trash`,
    /// `STORE_LABELS All +3 [\Inbox]`, `STORE_FLAGS All -3 SEEN`,
    /// `EXPUNGE Trash 1`, `SEARCH_MSGID All 42`.
    pub fn write_calls(&self) -> Vec<String> {
        self.lock().write_calls.clone()
    }

    pub fn set_uidvalidity(&mut self, v: u32) {
        self.lock()
            .folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .uidvalidity = v;
    }

    /// Gmail category of an All Mail message, for `category:<c>` searches.
    pub fn set_category(&mut self, uid: u32, category: &str) {
        self.lock().categories.insert(uid, category.into());
    }

    /// A draft in All Mail with `raw` as its content, as if written in
    /// Gmail. Returns its `gm_msgid`.
    pub fn add_draft(&mut self, raw: &[u8]) -> u64 {
        let id = self.lock().add_draft(raw, None);
        self.changed();
        id
    }

    /// Gmail web or the phone saved the draft `gm_msgid` again: a new
    /// message in the same thread; the old one is gone. Returns the new
    /// `gm_msgid`.
    pub fn edit_draft(&mut self, gm_msgid: u64, raw: &[u8]) -> u64 {
        let id = {
            let mut s = self.lock();
            let thrid = s.remove_from_all(gm_msgid).expect("draft exists").gm_thrid;
            s.add_draft(raw, Some(thrid))
        };
        self.changed();
        id
    }

    /// The draft was sent or deleted elsewhere.
    pub fn remove_draft(&mut self, gm_msgid: u64) {
        self.lock().remove_from_all(gm_msgid).expect("draft exists");
        self.changed();
    }

    /// `(gm_msgid, raw)` of every draft in All Mail, in UID order.
    pub fn drafts(&self) -> Vec<(u64, Vec<u8>)> {
        let s = self.lock();
        s.folders[&SpecialUse::All]
            .msgs
            .values()
            .filter(|m| m.labels.iter().any(|l| l == "\\Draft"))
            .map(|m| {
                (
                    m.gm_msgid,
                    s.raw_of.get(&m.gm_msgid).cloned().unwrap_or_default(),
                )
            })
            .collect()
    }

    /// `gm_msgid`s in a folder, in UID order.
    pub fn msgids_in(&self, folder: SpecialUse) -> Vec<u64> {
        self.lock().folders[&folder]
            .msgs
            .values()
            .map(|m| m.gm_msgid)
            .collect()
    }

    /// The next APPEND stores the draft, but the connection breaks before
    /// the answer.
    pub fn lose_append_answer(&mut self) {
        self.lock().lose_append_answer = true;
    }

    pub fn set_raw(&mut self, uid: u32, raw: Vec<u8>) {
        self.lock().raw.insert(uid, raw);
    }

    pub fn fetch_meta_calls(&self) -> Vec<(SpecialUse, RangeInclusive<u32>)> {
        self.lock().fetch_meta_calls.clone()
    }

    pub fn fetch_changed_calls(&self) -> Vec<(SpecialUse, u64, RangeInclusive<u32>)> {
        self.lock().fetch_changed_calls.clone()
    }

    pub fn search_all_calls(&self) -> usize {
        self.lock().search_all_calls
    }

    pub fn fetch_raw_calls(&self) -> usize {
        self.lock().fetch_raw_calls.len()
    }

    /// UIDs passed to `fetch_raw`, in call order.
    pub fn fetch_raw_uids(&self) -> Vec<u32> {
        self.lock().fetch_raw_calls.clone()
    }

    pub fn select_calls(&self) -> Vec<SpecialUse> {
        self.lock().select_calls.clone()
    }

    pub fn search_raw_calls(&self) -> usize {
        self.lock().search_raw_calls
    }

    /// What `search_raw(query)` returns in All Mail.
    pub fn set_search_result(&mut self, query: &str, uids: &[u32]) {
        self.lock()
            .search_results
            .insert(query.into(), uids.to_vec());
    }

    pub fn set_idle_blind(&mut self, blind: bool) {
        self.lock().idle_blind = blind;
    }

    /// The IDLEs running now never return, as on a connection that died
    /// while the Mac slept. Later ones work.
    pub fn hang_idle(&mut self) {
        self.lock().hang_idle = true;
        self.changed();
    }

    /// Makes every `fetch_meta`, `fetch_changed` and `fetch_raw` take `d`.
    pub fn set_fetch_delay(&mut self, d: Duration) {
        self.lock().fetch_delay = d;
    }

    async fn fetch_latency(&self) {
        let d = self.lock().fetch_delay;
        if !d.is_zero() {
            tokio::time::sleep(d).await;
        }
    }

    /// The `max` of every `idle_wait` call.
    pub fn idle_calls(&self) -> Vec<Duration> {
        self.lock().idle_calls.clone()
    }

    pub fn clear_calls(&mut self) {
        let mut s = self.lock();
        s.fetch_meta_calls.clear();
        s.fetch_changed_calls.clear();
        s.search_all_calls = 0;
        s.fetch_raw_calls.clear();
        s.idle_calls.clear();
        s.select_calls.clear();
        s.search_raw_calls = 0;
        s.write_calls.clear();
    }

    fn selected(&self) -> Result<SpecialUse> {
        self.selected
            .ok_or_else(|| CoreError::Imap("no folder selected".into()))
    }
}

impl ImapOps for FakeImap {
    async fn select(&mut self, folder: SpecialUse) -> Result<SelectInfo> {
        let info = {
            let mut s = self.lock();
            s.tick()?;
            let f = &s.folders[&folder];
            SelectInfo {
                uidvalidity: f.uidvalidity,
                uidnext: f.uidnext,
                highestmodseq: s.modseq,
                exists: f.msgs.len() as u32,
            }
        };
        self.lock().select_calls.push(folder);
        self.selected = Some(folder);
        Ok(info)
    }

    async fn fetch_meta(&mut self, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        let name = self.selected()?;
        self.fetch_latency().await;
        let mut s = self.lock();
        s.tick()?;
        let out = s.folders[&name]
            .msgs
            .range(uids.clone())
            .map(|(_, m)| m.clone())
            .collect();
        s.fetch_meta_calls.push((name, uids));
        Ok(out)
    }

    async fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        let name = self.selected()?;
        self.fetch_latency().await;
        let mut s = self.lock();
        s.tick()?;
        let out = s.folders[&name]
            .msgs
            .range(uids.clone())
            .filter(|(_, m)| m.modseq > since_modseq)
            .map(|(uid, m)| FlagUpdate {
                uid: *uid,
                flags: m.flags,
                labels: m.labels.clone(),
                modseq: m.modseq,
            })
            .collect();
        s.fetch_changed_calls.push((name, since_modseq, uids));
        Ok(out)
    }

    async fn search_all_uids(&mut self) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.tick()?;
        s.search_all_calls += 1;
        Ok(s.folders[&name].msgs.keys().copied().collect())
    }

    async fn search_raw_in(
        &mut self,
        uids: RangeInclusive<u32>,
        gmail_query: &str,
    ) -> Result<Vec<u32>> {
        let mut found = self.search_raw(gmail_query).await?;
        found.retain(|uid| uids.contains(uid));
        Ok(found)
    }

    async fn search_raw(&mut self, gmail_query: &str) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.tick()?;
        s.search_raw_calls += 1;
        if let Some(e) = s.command_failures.remove("SEARCH_RAW") {
            return Err(e);
        }
        if let Some(uids) = s.search_results.get(gmail_query) {
            return Ok(if name == SpecialUse::All {
                uids.clone()
            } else {
                Vec::new()
            });
        }
        if gmail_query == "has:attachment" {
            return Ok(Vec::new());
        }
        let Some(cat) = gmail_query.strip_prefix("category:") else {
            return Err(CoreError::Imap(format!(
                "fake does not support query {gmail_query:?}"
            )));
        };
        if name != SpecialUse::All {
            return Ok(Vec::new());
        }
        Ok(s.folders[&name]
            .msgs
            .keys()
            .filter(|uid| s.categories.get(uid).is_some_and(|c| c == cat))
            .copied()
            .collect())
    }

    async fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        let name = self.selected()?;
        self.fetch_latency().await;
        let mut s = self.lock();
        s.tick()?;
        s.fetch_raw_calls.push(uid);
        if let Some(e) = s.command_failures.remove("FETCH_RAW") {
            return Err(e);
        }
        if !s.folders[&name].msgs.contains_key(&uid) {
            return Err(CoreError::NotFound);
        }
        let msgid = s.folders[&name].msgs[&uid].gm_msgid;
        s.raw_of
            .get(&msgid)
            .or_else(|| s.raw.get(&uid))
            .cloned()
            .ok_or(CoreError::NotFound)
    }

    async fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        let sign = if add { '+' } else { '-' };
        s.write_tick(
            "STORE_LABELS",
            format!("STORE_LABELS {name:?} {sign}{} {labels:?}", uid_list(uids)),
        )?;
        let modseq = s.modseq + 1;
        let f = s.folders.get_mut(&name).expect("known folder");
        let mut answered = Vec::new();
        for uid in uids {
            if let Some(m) = f.msgs.get_mut(uid) {
                for l in labels {
                    m.labels.retain(|x| x != l);
                    if add {
                        m.labels.push((*l).to_owned());
                    }
                }
                m.modseq = modseq;
                answered.push(*uid);
            }
        }
        answered.sort_unstable();
        answered.dedup();
        if !answered.is_empty() {
            s.modseq = modseq;
            s.pending_change = true;
        }
        Ok(answered)
    }

    async fn store_flags(&mut self, uids: &[u32], add: bool, flags: Flags) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        let sign = if add { '+' } else { '-' };
        s.write_tick(
            "STORE_FLAGS",
            format!("STORE_FLAGS {name:?} {sign}{} {flags:?}", uid_list(uids)),
        )?;
        let modseq = s.modseq + 1;
        let f = s.folders.get_mut(&name).expect("known folder");
        let mut answered = Vec::new();
        for uid in uids {
            if let Some(m) = f.msgs.get_mut(uid) {
                m.flags.set(flags, add);
                m.modseq = modseq;
                answered.push(*uid);
            }
        }
        answered.sort_unstable();
        answered.dedup();
        if !answered.is_empty() {
            s.modseq = modseq;
            s.pending_change = true;
        }
        Ok(answered)
    }

    async fn move_uids(&mut self, uids: &[u32], to: SpecialUse) -> Result<Vec<(u32, u32)>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.write_tick("MOVE", format!("MOVE {name:?} {}->{to:?}", uid_list(uids)))?;
        if name == to {
            return Err(CoreError::Imap("cannot move into the same folder".into()));
        }
        let mut pairs = Vec::new();
        for uid in uids {
            let Some(mut m) = s
                .folders
                .get_mut(&name)
                .expect("known folder")
                .msgs
                .remove(uid)
            else {
                continue;
            };
            m.uid = s.folders[&to].uidnext;
            pairs.push((*uid, m.uid));
            s.add_to(to, m);
        }
        drop(s);
        self.changed();
        Ok(pairs)
    }

    async fn expunge_uids(&mut self, uids: &[u32]) -> Result<()> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.write_tick("EXPUNGE", format!("EXPUNGE {name:?} {}", uid_list(uids)))?;
        if !matches!(name, SpecialUse::Trash | SpecialUse::Junk) {
            return Err(CoreError::Imap(format!(
                "fake refuses to expunge in {name:?}"
            )));
        }
        let f = s.folders.get_mut(&name).expect("known folder");
        for uid in uids {
            f.msgs.remove(uid);
        }
        s.modseq += 1;
        s.pending_change = true;
        drop(s);
        self.changed();
        Ok(())
    }

    async fn search_msgid(&mut self, gm_msgid: u64) -> Result<Option<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.write_tick("SEARCH_MSGID", format!("SEARCH_MSGID {name:?} {gm_msgid}"))?;
        Ok(s.folders[&name]
            .msgs
            .values()
            .find(|m| m.gm_msgid == gm_msgid)
            .map(|m| m.uid))
    }

    async fn search_thrid(&mut self, gm_thrid: u64) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.tick()?;
        Ok(s.folders[&name]
            .msgs
            .values()
            .filter(|m| m.gm_thrid == gm_thrid)
            .map(|m| m.uid)
            .collect())
    }

    async fn search_message_id(&mut self, id: &str) -> Result<Vec<u32>> {
        crate::gmail::check_message_id(id)?;
        let name = self.selected()?;
        let mut s = self.lock();
        s.tick()?;
        Ok(s.folders[&name]
            .msgs
            .values()
            .filter(|m| m.message_id.as_deref().map(|i| i.trim_matches(['<', '>'])) == Some(id))
            .map(|m| m.uid)
            .collect())
    }

    async fn append_draft(&mut self, raw: &[u8]) -> Result<()> {
        let lost = {
            let mut s = self.lock();
            s.write_tick("APPEND", "APPEND Drafts".into())?;
            s.add_draft(raw, None);
            std::mem::take(&mut s.lose_append_answer)
        };
        self.changed();
        if lost {
            return Err(CoreError::Imap("connection lost".into()));
        }
        Ok(())
    }
}

fn uid_list(uids: &[u32]) -> String {
    uids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl Idle for FakeImap {
    async fn idle_wait(&mut self, max: Duration) -> Result<IdleOutcome> {
        let notified = self.changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let mut s = self.lock();
            s.tick()?;
            s.idle_calls.push(max);
            if s.idle_blind {
                s.pending_change = false;
            } else if std::mem::take(&mut s.pending_change) {
                return Ok(IdleOutcome::Changed);
            }
        }
        let blind = self.lock().idle_blind;
        if blind {
            tokio::time::sleep(max).await;
            return Ok(IdleOutcome::Timeout);
        }
        tokio::select! {
            _ = notified => {
                if std::mem::take(&mut self.lock().hang_idle) {
                    std::future::pending::<()>().await;
                }
                self.lock().pending_change = false;
                Ok(IdleOutcome::Changed)
            }
            _ = tokio::time::sleep(max) => Ok(IdleOutcome::Timeout),
        }
    }
}
