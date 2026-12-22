//! `MailService`: the one API the UI (Tauri), the CLI and the MCP server
//! call. It owns the local store, starts background sync, and serves
//! reads, fetching what is missing on demand.

use crate::auth::{KeychainStore, OAuthClient, TokenManager};
use crate::blobs::BlobStore;
use crate::events::{CoreEvent, EventBus, SyncHealth};
use crate::gmail::{GmailSession, Idle, ImapOps, SpecialUse, trusted_sender};
use crate::lock::SyncLock;
use crate::mime::{self, ParsedMessage, PartInfo};
use crate::ops;
use crate::remote::RemoteFetcher;
use crate::render::{self, RemotePolicy, RenderOpts, Rendered};
use crate::search::{SearchHit, parse_query};
use crate::store::{
    Action, Applied, BodyState, MessageSummary, OpId, Scope, Store, ThreadCursor, ThreadSummary,
    View,
};
use crate::sync::incremental::{self, SyncReport};
use crate::sync::scheduler::{LAST_SYNC_KEY, Scheduler, SchedulerConfig, SchedulerHandle};
use crate::sync::{initial, unix_now};
use crate::{AccountId, AuthError, CoreError, Result};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{Notify, broadcast};

const CLIENT_SECRET_KEY: &str = "client_secret_path";
/// Longest wait for one on-demand IMAP step (connect, or select + fetch).
const ON_DEMAND_TIMEOUT: Duration = Duration::from_secs(20);
/// Most bytes of remote images kept in the cache; the oldest go first.
const REMOTE_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Remote image requests of one mail served at once; the rest wait.
const REMOTE_IMAGES_AT_ONCE: usize = 6;

type BoxFuture<S> = Pin<Box<dyn Future<Output = Result<S>> + Send>>;

/// Opens a new IMAP connection.
trait Connect<S>: Send + Sync {
    fn connect(&self) -> BoxFuture<S>;
}

impl<S, F, Fut> Connect<S> for F
where
    F: Fn() -> Fut + Send + Sync,
    Fut: Future<Output = Result<S>> + Send + 'static,
{
    fn connect(&self) -> BoxFuture<S> {
        Box::pin(self())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadDetail {
    pub thrid: u64,
    pub subject: String,
    /// Oldest first.
    pub messages: Vec<MessageSummary>,
    /// The view the newest message sits in; actions on the thread work
    /// there.
    pub scope: Scope,
}

/// What `undo` needs to take an action back. Kept by the caller, in
/// memory only.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UndoToken(pub Vec<OpId>);

fn scope_of(special_use: Option<&str>) -> Scope {
    match special_use {
        Some("\\Trash") => Scope::Trash,
        Some("\\Junk") => Scope::Spam,
        _ => Scope::Mail,
    }
}

pub struct MailService<S> {
    data_dir: PathBuf,
    acct: AccountId,
    email: String,
    store: Mutex<Store>,
    blobs: BlobStore,
    bus: EventBus,
    connect: Arc<dyn Connect<S>>,
    /// A connection kept for on-demand reads (bodies, server search), so
    /// they do not pay for a new TLS and login each time.
    on_demand: tokio::sync::Mutex<Option<S>>,
    cfg: SchedulerConfig,
    remote: RemoteFetcher,
    /// Messages last rendered with remote images allowed; only these may
    /// load `mail://localhost/remote/…`, at most
    /// [`REMOTE_IMAGES_AT_ONCE`] at a time.
    remote_ok: std::sync::Mutex<std::collections::HashMap<u64, Arc<tokio::sync::Semaphore>>>,
    /// Tells the sync worker that an action is waiting.
    ops_queued: Arc<Notify>,
}

/// `~/Library/Application Support/mailclient`.
pub fn default_data_dir() -> Result<PathBuf> {
    let home =
        std::env::var_os("HOME").ok_or_else(|| CoreError::Parse("HOME is not set".into()))?;
    Ok(PathBuf::from(home).join("Library/Application Support/mailclient"))
}

impl MailService<GmailSession> {
    /// Opens the service for the signed-in account.
    pub fn open(data_dir: &Path) -> Result<Self> {
        let store = Store::open(&data_dir.join("mail.db"))?;
        let (_, email) = store.first_account()?.ok_or(AuthError::InvalidGrant)?;
        let secret = store
            .kv_get(CLIENT_SECRET_KEY)?
            .ok_or(AuthError::InvalidGrant)?;
        drop(store);
        Self::for_gmail(data_dir, &email, Path::new(&secret))
    }

    /// Browser sign-in. Keeps the refresh token in the Keychain and
    /// remembers the account Google reports and the client secret path.
    pub async fn login(data_dir: &Path, client_secret: &Path) -> Result<Self> {
        let client_secret = std::path::absolute(client_secret)?;
        let tm = TokenManager::sign_in(
            OAuthClient::from_file(&client_secret)?,
            Arc::new(KeychainStore::new()?),
            |url| {
                // Best effort: the caller also prints nothing secret here.
                let _ = std::process::Command::new("open")
                    .arg(url.as_str())
                    .status();
            },
        )
        .await?;
        let svc = Self::for_gmail(data_dir, tm.email(), &client_secret)?;
        svc.lock()
            .kv_set(CLIENT_SECRET_KEY, &client_secret.to_string_lossy())?;
        Ok(svc)
    }

    fn for_gmail(data_dir: &Path, email: &str, client_secret: &Path) -> Result<Self> {
        let tm = Arc::new(TokenManager::new(
            OAuthClient::from_file(client_secret)?,
            Arc::new(KeychainStore::new()?),
            email,
        ));
        let email = email.to_owned();
        Self::with_connector(data_dir, &email.clone(), move || {
            let (tm, email) = (tm.clone(), email.clone());
            async move { GmailSession::connect(&email, &tm).await }
        })
    }
}

impl<S> MailService<S>
where
    S: ImapOps + Idle + Send + 'static,
{
    /// A service whose IMAP connections come from `connect` (tests use a
    /// fake server).
    pub fn with_connector<F, Fut>(data_dir: &Path, email: &str, connect: F) -> Result<Self>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<S>> + Send + 'static,
    {
        std::fs::create_dir_all(data_dir)?;
        let mut store = Store::open(&data_dir.join("mail.db"))?;
        let acct = store.ensure_account(email)?;
        Ok(MailService {
            data_dir: data_dir.to_path_buf(),
            acct,
            email: email.to_owned(),
            store: Mutex::new(store),
            blobs: BlobStore::new(data_dir.join("blobs")),
            bus: EventBus::new(),
            connect: Arc::new(connect),
            on_demand: tokio::sync::Mutex::new(None),
            cfg: SchedulerConfig::default(),
            remote: RemoteFetcher::new(),
            remote_ok: Default::default(),
            ops_queued: Arc::new(Notify::new()),
        })
    }

    pub fn account(&self) -> AccountId {
        self.acct
    }

    /// The account's address.
    pub fn email(&self) -> &str {
        &self.email
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("mail.db")
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().expect("store lock")
    }

    /// Starts background sync with its own database connection.
    pub fn start_sync(&self) -> Result<SchedulerHandle> {
        let lock = SyncLock::acquire(&self.data_dir)?;
        let store = Store::open(&self.db_path())?;
        let connect = self.connect.clone();
        Ok(Scheduler::spawn(
            self.cfg.clone(),
            self.acct,
            move || connect.connect(),
            store,
            self.blobs.clone(),
            self.bus.clone(),
            self.ops_queued.clone(),
        )
        .hold(lock))
    }

    /// One header sync pass in the foreground (no bodies). Queued actions
    /// are sent first.
    pub async fn sync_once(&self) -> Result<SyncReport> {
        let _lock = SyncLock::acquire(&self.data_dir)?;
        let mut store = Store::open(&self.db_path())?;
        // Actions left `running` by a run that was cut off. The lock is
        // ours, so no other process is sending them.
        store.requeue_running(self.acct)?;
        let report = self
            .with_conn(async |conn| {
                ops::drain(conn, &mut store, self.acct, &self.bus, unix_now()).await?;
                let synced = SpecialUse::SYNCED.map(SpecialUse::attr);
                if !store.initial_sync_done(self.acct, &synced)? {
                    initial::run(conn, &mut store, self.acct, self.cfg.initial_window).await?;
                }
                incremental::shallow(conn, &mut store, self.acct).await
            })
            .await?;
        store.kv_set(LAST_SYNC_KEY, &unix_now().to_string())?;
        Ok(report)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.bus.subscribe()
    }

    pub fn list_threads(
        &self,
        view: View,
        after: Option<ThreadCursor>,
        limit: u32,
    ) -> Result<Vec<ThreadSummary>> {
        self.lock().list_threads(self.acct, view, after, limit)
    }

    pub fn unread_threads(&self, view: View) -> Result<u32> {
        self.lock().unread_threads(self.acct, view)
    }

    pub fn get_thread(&self, thrid: u64) -> Result<ThreadDetail> {
        let messages = self.lock().thread_messages(self.acct, thrid)?;
        let first = messages.first().ok_or(CoreError::NotFound)?;
        let newest = messages.last().ok_or(CoreError::NotFound)?;
        let st = self.lock();
        let folder = st.message_location(self.acct, newest.gm_msgid)?;
        let special = folder
            .map(|(f, _)| st.folder_special_use(f))
            .transpose()?
            .flatten();
        drop(st);
        Ok(ThreadDetail {
            thrid,
            subject: first.subject.clone(),
            scope: scope_of(special.as_deref()),
            messages,
        })
    }

    /// Applies `action` to the thread's messages in `scope` at once, and
    /// queues it for Gmail. The token undoes it.
    pub fn act(&self, thrid: u64, scope: Scope, action: Action) -> Result<UndoToken> {
        let applied = self.lock().apply_action(self.acct, thrid, scope, action)?;
        Ok(UndoToken(self.announce(applied)))
    }

    /// Takes an action back. Goes through this service's store: it
    /// remembers what finished actions did.
    pub fn undo(&self, token: UndoToken) -> Result<()> {
        let applied = self.lock().undo(self.acct, &token.0)?;
        self.announce(applied);
        Ok(())
    }

    /// Marks every unread message of the thread read, in all folders.
    pub fn mark_read(&self, thrid: u64) -> Result<()> {
        let applied = self.lock().apply_mark_read_all(self.acct, thrid)?;
        self.announce(applied);
        Ok(())
    }

    /// Tells the UI which threads changed and the worker that work is
    /// waiting. Returns the queued ops.
    fn announce(&self, applied: Applied) -> Vec<OpId> {
        if !applied.threads.is_empty() {
            self.bus.emit(CoreEvent::ThreadsChanged(applied.threads));
        }
        if !applied.ops.is_empty() {
            self.ops_queued.notify_one();
        }
        applied.ops
    }

    pub fn get_message(&self, gm_msgid: u64) -> Result<MessageSummary> {
        let st = self.lock();
        let thrid = *st
            .thread_ids(self.acct, &[gm_msgid])?
            .first()
            .ok_or(CoreError::NotFound)?;
        st.thread_messages(self.acct, thrid)?
            .into_iter()
            .find(|m| m.gm_msgid == gm_msgid)
            .ok_or(CoreError::NotFound)
    }

    /// The parsed body; downloaded now, ahead of the queue, if missing.
    pub async fn get_message_body(&self, gm_msgid: u64) -> Result<ParsedMessage> {
        let (state, blob, location) = {
            let st = self.lock();
            (
                st.body_state(self.acct, gm_msgid)?,
                st.raw_blob(self.acct, gm_msgid)?,
                st.message_location(self.acct, gm_msgid)?,
            )
        };
        if let (BodyState::Ready | BodyState::Failed, Some(h)) = (state, &blob) {
            return Ok(mime::parse(&self.blobs.get(h)?));
        }
        let (folder, uid) = location.ok_or(CoreError::NotFound)?;
        let special = self
            .lock()
            .folder_special_use(folder)?
            .and_then(|a| SpecialUse::from_attr(&a))
            .ok_or(CoreError::NotFound)?;
        let raw = self
            .with_conn(async |conn| {
                conn.select(special).await?;
                conn.fetch_raw(uid).await
            })
            .await?;
        let hash = self.blobs.put(&raw)?;
        let parsed = mime::parse(&raw);
        self.lock()
            .store_body(self.acct, gm_msgid, &hash, raw.len() as u64, &parsed)?;
        Ok(parsed)
    }

    /// The parsed body if it is downloaded; never touches the network.
    pub fn cached_body(&self, gm_msgid: u64) -> Result<Option<ParsedMessage>> {
        let (state, blob) = {
            let st = self.lock();
            (
                st.body_state(self.acct, gm_msgid)?,
                st.raw_blob(self.acct, gm_msgid)?,
            )
        };
        match (state, blob) {
            (BodyState::Ready | BodyState::Failed, Some(h)) => {
                Ok(Some(mime::parse(&self.blobs.get(&h)?)))
            }
            _ => Ok(None),
        }
    }

    /// Whether the message sits in the Spam folder.
    pub fn in_spam(&self, gm_msgid: u64) -> Result<bool> {
        let st = self.lock();
        let Some((folder, _)) = st.message_location(self.acct, gm_msgid)? else {
            return Ok(false);
        };
        Ok(st.folder_special_use(folder)?.as_deref() == Some(SpecialUse::Junk.attr()))
    }

    /// Whether this mail may load remote content without asking: its `From:`
    /// address is on the allow list and Gmail authenticated that domain for
    /// this message, since anyone can write any `From:`. A `From:` that does not
    /// clearly name one address, or a mail the parser cannot read, is not
    /// trusted.
    fn sender_trusted(&self, gm_msgid: u64) -> Result<bool> {
        let Some(h) = self.lock().raw_blob(self.acct, gm_msgid)? else {
            return Ok(false);
        };
        let raw = self.blobs.get(&h)?;
        let addr = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            mail_parser::MessageParser::default()
                .parse_headers(&raw[..])
                .and_then(|m| trusted_sender(&m).map(|(_, address)| address))
        }))
        .ok()
        .flatten();
        let Some(addr) = addr else {
            return Ok(false);
        };
        Ok(
            self.lock().sender_allowed(self.acct, &addr)?
                && mime::sender_authenticated(&raw, &addr),
        )
    }

    /// The mail as a safe document; `None` until its body is downloaded.
    /// Remote images load when the user asked (`show_images`) or always
    /// allows the sender and Gmail authenticated it, never in spam.
    pub fn render_message(
        &self,
        gm_msgid: u64,
        plain: bool,
        show_images: bool,
    ) -> Result<Option<Rendered>> {
        let Some(parsed) = self.cached_body(gm_msgid)? else {
            return Ok(None);
        };
        let allowed = (show_images || self.sender_trusted(gm_msgid)?) && !self.in_spam(gm_msgid)?;
        let remote = if allowed {
            RemotePolicy::Allow
        } else {
            RemotePolicy::Block
        };
        let mut ok = self.remote_ok.lock().unwrap();
        if allowed {
            ok.entry(gm_msgid)
                .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(REMOTE_IMAGES_AT_ONCE)));
        } else {
            ok.remove(&gm_msgid);
        }
        drop(ok);
        Ok(Some(render::render(
            &parsed,
            gm_msgid,
            &RenderOpts { plain, remote },
        )))
    }

    /// One attachment or inline part of a downloaded message.
    pub fn attachment(&self, gm_msgid: u64, idx: u32) -> Result<(PartInfo, Vec<u8>)> {
        let h = self
            .lock()
            .raw_blob(self.acct, gm_msgid)?
            .ok_or(CoreError::NotFound)?;
        let raw = self.blobs.get(&h)?;
        let info = mime::parse(&raw)
            .parts
            .into_iter()
            .find(|p| p.idx == idx)
            .ok_or(CoreError::NotFound)?;
        let bytes = mime::part_bytes(&raw, idx).ok_or(CoreError::NotFound)?;
        Ok((info, bytes))
    }

    /// "Always show images" from this address or domain.
    pub fn allow_sender(&self, sender_or_domain: &str) -> Result<()> {
        self.lock().allow_sender(self.acct, sender_or_domain)
    }

    /// Image `n` of the message's proxied remote images, from the cache or
    /// fetched now. Refused for spam.
    pub async fn remote_image(&self, gm_msgid: u64, n: u32) -> Result<(String, Vec<u8>)> {
        if self.in_spam(gm_msgid)? {
            return Err(CoreError::Refused("remote content in spam".into()));
        }
        let gate = self
            .remote_ok
            .lock()
            .unwrap()
            .get(&gm_msgid)
            .cloned()
            .ok_or_else(|| CoreError::Refused("remote images not allowed".into()))?;
        // Bounds the memory one mail's images take at once.
        let _permit = gate
            .acquire()
            .await
            .map_err(|_| CoreError::Refused("remote images not allowed".into()))?;
        let parsed = self.cached_body(gm_msgid)?.ok_or(CoreError::NotFound)?;
        let url = render::remote_urls(&parsed)
            .into_iter()
            .nth(n as usize)
            .ok_or(CoreError::NotFound)?;
        let cached = self.lock().remote_cached(&url)?;
        if let Some((mime, h)) = cached {
            match self.blobs.get(&h) {
                Ok(bytes) => return Ok((mime, bytes)),
                // Its blob went in a trim meanwhile: fetch it again.
                Err(CoreError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        let (mime, bytes) = self.remote.fetch_image(&url).await?;
        let h = self.blobs.put(&bytes)?;
        let unused = {
            let mut st = self.lock();
            st.remote_cache_put(&url, &mime, &h, bytes.len() as u64)?;
            st.remote_cache_trim(REMOTE_CACHE_MAX_BYTES)?
        };
        for u in unused {
            // Best effort: a blob left behind is only wasted space.
            let _ = self.blobs.remove(&u);
        }
        Ok((mime, bytes))
    }

    /// Local search only: never touches the network.
    pub fn search_local(&self, q: &str, limit: u32) -> Result<Vec<SearchHit>> {
        self.lock().search_local(self.acct, &parse_query(q), limit)
    }

    /// Gmail's own search (`X-GM-RAW`), newest first, one hit per thread,
    /// skipping the threads in `exclude` (already shown from local search).
    /// Messages not synced yet get their headers fetched now.
    pub async fn search_server(
        &self,
        q: &str,
        limit: u32,
        exclude: &[u64],
    ) -> Result<Vec<SearchHit>> {
        let ids = self
            .with_conn(async |conn| {
                conn.select(SpecialUse::All).await?;
                let mut uids = conn.search_raw(q).await?;
                uids.sort_unstable_by(|a, b| b.cmp(a)); // newest first
                let mut found = Vec::new();
                for uid in uids {
                    let known = {
                        let st = self.lock();
                        let all = st.folder_id(self.acct, SpecialUse::All.attr())?;
                        all.map(|f| st.msgid_for_uid(f, uid)).transpose()?.flatten()
                    };
                    match known {
                        Some(id) => found.push(id),
                        None => {
                            let metas = conn.fetch_meta(uid..=uid).await?;
                            let mut st = self.lock();
                            let all =
                                st.ensure_special_folder(self.acct, SpecialUse::All.attr())?;
                            st.upsert_messages(self.acct, all, &metas)?;
                            found.extend(metas.iter().map(|m| m.gm_msgid));
                        }
                    }
                }
                Ok(found)
            })
            .await?;
        let query = parse_query(q);
        let st = self.lock();
        let mut seen: Vec<u64> = exclude.to_vec();
        let mut hits = Vec::new();
        for id in ids {
            if hits.len() >= limit as usize {
                break;
            }
            if let Some(hit) = st.search_hit(self.acct, id, &query)?
                && !seen.contains(&hit.thrid)
            {
                seen.push(hit.thrid);
                hits.push(hit);
            }
        }
        Ok(hits)
    }

    /// Sync health as stored by the last successful pass (any process).
    pub fn health(&self) -> Result<SyncHealth> {
        let st = self.lock();
        let last = st
            .kv_get(LAST_SYNC_KEY)?
            .and_then(|v| v.parse::<i64>().ok());
        let warn_after = self.cfg.health_warn_after.as_secs() as i64;
        let quiet = last.map(|t| unix_now() - t);
        let fresh = quiet.is_some_and(|q| q < warn_after);
        let (pending_ops, failed_ops) = st.op_counts(self.acct)?;
        Ok(SyncHealth {
            last_success_at: last,
            connected: fresh,
            warning: (!fresh).then(|| match quiet {
                Some(q) => format!("No successful sync for {} min", q / 60),
                None => "Never synced".to_owned(),
            }),
            pending_bodies: st.pending_bodies(self.acct)?,
            pending_ops,
            failed_ops,
        })
    }

    /// Runs `op` on the on-demand connection, connecting if needed. A
    /// failed or stalled operation drops the connection so the next call
    /// reconnects: after sleep or a network change the old one can be
    /// half-open and would otherwise hang every later call.
    async fn with_conn<T>(&self, op: impl AsyncFnOnce(&mut S) -> Result<T>) -> Result<T> {
        let timed_out = || CoreError::Imap("Gmail did not answer in time".into());
        let mut slot = self.on_demand.lock().await;
        let mut conn = match slot.take() {
            Some(c) => c,
            None => tokio::time::timeout(ON_DEMAND_TIMEOUT, self.connect.connect())
                .await
                .map_err(|_| timed_out())??,
        };
        let out = tokio::time::timeout(ON_DEMAND_TIMEOUT, op(&mut conn))
            .await
            .unwrap_or_else(|_| Err(timed_out()));
        if out.is_ok() {
            *slot = Some(conn);
        }
        out
    }
}
