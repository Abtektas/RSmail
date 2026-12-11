//! An in-memory Gmail with call recording and failure injection.

use crate::gmail::{FlagUpdate, ImapOps, SelectInfo, SpecialUse};
use crate::store::MessageMeta;
use crate::{CoreError, Result};
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;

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

pub struct FakeImap {
    folders: HashMap<SpecialUse, Folder>,
    selected: Option<SpecialUse>,
    modseq: u64,
    categories: HashMap<u32, String>,
    raw: HashMap<u32, Vec<u8>>,
    /// Calls that still succeed before one injected failure.
    fail_after: Option<usize>,
    /// Error returned by the next call.
    fail_next: Option<CoreError>,
    fetch_meta_calls: Vec<(SpecialUse, RangeInclusive<u32>)>,
    fetch_changed_calls: Vec<(SpecialUse, u64, RangeInclusive<u32>)>,
    search_all_calls: usize,
    fetch_raw_calls: Vec<u32>,
}

impl Default for FakeImap {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeImap {
    pub fn new() -> Self {
        FakeImap {
            folders: SpecialUse::SYNCED
                .into_iter()
                .map(|f| (f, Folder::new()))
                .collect(),
            selected: None,
            modseq: 1,
            categories: HashMap::new(),
            raw: HashMap::new(),
            fail_after: None,
            fail_next: None,
            fetch_meta_calls: Vec::new(),
            fetch_changed_calls: Vec::new(),
            search_all_calls: 0,
            fetch_raw_calls: Vec::new(),
        }
    }

    /// Adds a message to All Mail at `meta.uid`.
    pub fn add(&mut self, meta: MessageMeta) {
        self.add_to(SpecialUse::All, meta);
    }

    pub fn add_to(&mut self, folder: SpecialUse, mut meta: MessageMeta) {
        self.modseq += 1;
        meta.modseq = self.modseq;
        let f = self.folders.get_mut(&folder).expect("known folder");
        f.uidnext = f.uidnext.max(meta.uid + 1);
        f.msgs.insert(meta.uid, meta);
    }

    /// Replaces the labels of an All Mail message and bumps its MODSEQ.
    pub fn set_labels(&mut self, uid: u32, labels: &[&str]) {
        self.modseq += 1;
        let modseq = self.modseq;
        let m = self.all_mut(uid);
        m.labels = labels.iter().map(|s| s.to_string()).collect();
        m.modseq = modseq;
    }

    /// Changes labels without bumping MODSEQ, as a server bug would.
    pub fn set_labels_silently(&mut self, uid: u32, labels: &[&str]) {
        self.all_mut(uid).labels = labels.iter().map(|s| s.to_string()).collect();
    }

    /// Moves an All Mail message to `folder`, where it gets a new UID.
    pub fn move_to(&mut self, uid: u32, folder: SpecialUse) {
        let mut m = self
            .folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .msgs
            .remove(&uid)
            .expect("message exists");
        m.uid = self.folders[&folder].uidnext;
        self.add_to(folder, m);
    }

    /// Reassigns every All Mail UID (`uid + offset`) under a new
    /// UIDVALIDITY.
    pub fn renumber(&mut self, offset: u32, uidvalidity: u32) {
        let f = self.folders.get_mut(&SpecialUse::All).expect("all");
        let old = std::mem::take(&mut f.msgs);
        for (uid, mut m) in old {
            m.uid = uid + offset;
            f.msgs.insert(m.uid, m);
        }
        f.uidnext += offset;
        f.uidvalidity = uidvalidity;
    }

    pub fn expunge(&mut self, uid: u32) {
        self.folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .msgs
            .remove(&uid);
    }

    /// The next `n` calls succeed, the one after fails once.
    pub fn fail_after(&mut self, n: usize) {
        self.fail_after = Some(n);
    }

    /// The next call fails with `e`.
    pub fn fail_with(&mut self, e: CoreError) {
        self.fail_next = Some(e);
    }

    pub fn set_uidvalidity(&mut self, v: u32) {
        self.folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .uidvalidity = v;
    }

    /// Gmail category of an All Mail message, for `category:<c>` searches.
    pub fn set_category(&mut self, uid: u32, category: &str) {
        self.categories.insert(uid, category.into());
    }

    pub fn set_raw(&mut self, uid: u32, raw: Vec<u8>) {
        self.raw.insert(uid, raw);
    }

    pub fn fetch_meta_calls(&self) -> Vec<(SpecialUse, RangeInclusive<u32>)> {
        self.fetch_meta_calls.clone()
    }

    pub fn fetch_changed_calls(&self) -> Vec<(SpecialUse, u64, RangeInclusive<u32>)> {
        self.fetch_changed_calls.clone()
    }

    pub fn search_all_calls(&self) -> usize {
        self.search_all_calls
    }

    pub fn fetch_raw_calls(&self) -> usize {
        self.fetch_raw_calls.len()
    }

    /// UIDs passed to `fetch_raw`, in call order.
    pub fn fetch_raw_uids(&self) -> Vec<u32> {
        self.fetch_raw_calls.clone()
    }

    pub fn clear_calls(&mut self) {
        self.fetch_meta_calls.clear();
        self.fetch_changed_calls.clear();
        self.search_all_calls = 0;
        self.fetch_raw_calls.clear();
    }

    fn all_mut(&mut self, uid: u32) -> &mut MessageMeta {
        self.folders
            .get_mut(&SpecialUse::All)
            .expect("all")
            .msgs
            .get_mut(&uid)
            .expect("message exists")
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

    fn current(&self) -> Result<(SpecialUse, &Folder)> {
        let f = self
            .selected
            .ok_or_else(|| CoreError::Imap("no folder selected".into()))?;
        Ok((f, &self.folders[&f]))
    }
}

impl ImapOps for FakeImap {
    async fn select(&mut self, folder: SpecialUse) -> Result<SelectInfo> {
        self.tick()?;
        self.selected = Some(folder);
        let f = &self.folders[&folder];
        Ok(SelectInfo {
            uidvalidity: f.uidvalidity,
            uidnext: f.uidnext,
            highestmodseq: self.modseq,
            exists: f.msgs.len() as u32,
        })
    }

    async fn fetch_meta(&mut self, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        self.tick()?;
        let (name, f) = self.current()?;
        let out = f.msgs.range(uids.clone()).map(|(_, m)| m.clone()).collect();
        self.fetch_meta_calls.push((name, uids));
        Ok(out)
    }

    async fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        self.tick()?;
        let (name, f) = self.current()?;
        let out = f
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
        self.fetch_changed_calls.push((name, since_modseq, uids));
        Ok(out)
    }

    async fn search_all_uids(&mut self) -> Result<Vec<u32>> {
        self.tick()?;
        self.search_all_calls += 1;
        let (_, f) = self.current()?;
        Ok(f.msgs.keys().copied().collect())
    }

    async fn search_raw(&mut self, gmail_query: &str) -> Result<Vec<u32>> {
        self.tick()?;
        let (name, f) = self.current()?;
        let Some(cat) = gmail_query.strip_prefix("category:") else {
            return Err(CoreError::Imap(format!(
                "fake does not support query {gmail_query:?}"
            )));
        };
        if name != SpecialUse::All {
            return Ok(Vec::new());
        }
        Ok(f.msgs
            .keys()
            .filter(|uid| self.categories.get(uid).is_some_and(|c| c == cat))
            .copied()
            .collect())
    }

    async fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        self.tick()?;
        self.fetch_raw_calls.push(uid);
        let (_, f) = self.current()?;
        if !f.msgs.contains_key(&uid) {
            return Err(CoreError::NotFound);
        }
        self.raw.get(&uid).cloned().ok_or(CoreError::NotFound)
    }
}
