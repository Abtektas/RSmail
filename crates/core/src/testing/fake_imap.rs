//! An in-memory Gmail with call recording and failure injection.
//!
//! Clones share the server state, like two connections to one account;
//! each clone has its own selected folder.

use crate::gmail::{FlagUpdate, Idle, IdleOutcome, ImapOps, SelectInfo, SpecialUse};
use crate::store::MessageMeta;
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
    select_calls: Vec<SpecialUse>,
    search_raw_calls: usize,
    /// IDLE does not report changes (to test the other triggers).
    idle_blind: bool,
    /// Answers for `search_raw` queries other than `category:`.
    search_results: HashMap<String, Vec<u32>>,
    /// Time each fetch takes, like a real server.
    fetch_delay: Duration,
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
        let mut s = self.lock();
        let f = s.folders.get_mut(&SpecialUse::All).expect("all");
        let old = std::mem::take(&mut f.msgs);
        for (uid, mut m) in old {
            m.uid = uid + offset;
            f.msgs.insert(m.uid, m);
        }
        f.uidnext += offset;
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

    async fn search_raw(&mut self, gmail_query: &str) -> Result<Vec<u32>> {
        let name = self.selected()?;
        let mut s = self.lock();
        s.tick()?;
        s.search_raw_calls += 1;
        if let Some(uids) = s.search_results.get(gmail_query) {
            return Ok(if name == SpecialUse::All {
                uids.clone()
            } else {
                Vec::new()
            });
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
        if !s.folders[&name].msgs.contains_key(&uid) {
            return Err(CoreError::NotFound);
        }
        s.raw.get(&uid).cloned().ok_or(CoreError::NotFound)
    }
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
                self.lock().pending_change = false;
                Ok(IdleOutcome::Changed)
            }
            _ = tokio::time::sleep(max) => Ok(IdleOutcome::Timeout),
        }
    }
}
