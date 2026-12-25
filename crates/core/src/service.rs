//! `MailService`: the one API the UI (Tauri), the CLI and the MCP server
//! call. It owns the local store, starts background sync, and serves
//! reads, fetching what is missing on demand.

mod secure;
pub use secure::{CardKey, Correspondent, Security};

use crate::accounts::{self, AccountNo, InAccount};
use crate::auth::{AppPassword, KeychainStore, Login, OAuthClient, Provider, TokenManager};
use crate::blobs::{BlobHash, BlobStore};
use crate::compose::import;
use crate::compose::mime::{ComposeError, MAX_SEND_BYTES, build, random_hex};
use crate::compose::prefill::{self, Original};
use crate::compose::{AttachmentRef, Draft, DraftId, DraftKind, DraftSync, SavedDraft, mail_text};
use crate::events::{CoreEvent, EventBus, SyncHealth};
use crate::gmail::{GmailSession, Idle, ImapOps, SpecialUse, trusted_sender};
use crate::lock::{SyncLock, private_dir};
use crate::microsoft::{GraphSender, GraphSession, Mailbox};
use crate::mime::{self, ParsedMessage, PartInfo};
use crate::ops;
use crate::outbox;
use crate::remote::RemoteFetcher;
use crate::render::{self, RemotePolicy, RenderOpts, Rendered, Translate};
use crate::repair;
use crate::search::{SearchHit, parse_query};
use crate::session::Session;
use crate::smime::Opened;
use crate::smtp::{GmailSmtp, NoSmtp, SmtpSender};
use crate::store::{
    Action, Applied, BodyState, InboxMessage, Kept, MessageSummary, OpId, OutboxId, Scope, Store,
    ThreadCursor, ThreadSummary, Unfinished, View,
};
use crate::summary;
use crate::sync::incremental::{self, SyncReport};
use crate::sync::scheduler::{
    LAST_SYNC_KEY, Outbound, Scheduler, SchedulerConfig, SchedulerHandle,
};
use crate::sync::{initial, unix_now};
use crate::translate::{self, Outcome};
use crate::{AccountId, AuthError, CoreError, Result};
use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{Notify, broadcast};

const CLIENT_SECRET_KEY: &str = "client_secret_path";
/// How the account signs in: [`APP_PASSWORD`], [`MICROSOFT`], else with Google.
const SIGN_IN_KEY: &str = "sign_in";
const MICROSOFT: &str = "microsoft";
const MICROSOFT_CLIENT_KEY: &str = "microsoft_client";
const MICROSOFT_TENANT_KEY: &str = "microsoft_tenant";
const APP_PASSWORD: &str = "app_password";
/// Longest wait for one on-demand IMAP step (connect, or select + fetch).
const ON_DEMAND_TIMEOUT: Duration = Duration::from_secs(20);
/// Seconds a sent mail waits so the user can undo it, unless they chose
/// another time.
pub const UNDO_SEND_SECS: i64 = 10;
/// Most bytes of remote images kept in the cache; the oldest go first.
const REMOTE_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Remote image requests of one mail served at once; the rest wait.
const REMOTE_IMAGES_AT_ONCE: usize = 6;

/// Decrypted mails kept in memory; the one opened first goes first.
const MAX_OPENED: usize = 30;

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

/// An app registration in Microsoft Entra ID. Neither part is a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrosoftClient {
    pub id: String,
    /// The organisation: its id or a domain of it. `None`: any.
    pub tenant: Option<String>,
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
    number: AccountNo,
    acct: AccountId,
    email: String,
    store: Mutex<Store>,
    blobs: BlobStore,
    /// Cached remote images, apart from `blobs`: trimming the cache deletes
    /// files, and must never reach a mail or an attachment with the same
    /// bytes. Images cached in `blobs` by older builds are fetched again.
    remote_blobs: BlobStore,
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
    /// Encrypted mails that a card opened. Nowhere else: their text never
    /// goes to the disk.
    opened: Mutex<VecDeque<(u64, Arc<Opened>)>>,
    /// Load remote images without asking, from every sender but not in spam.
    always_images: AtomicBool,
    /// Tells the sync worker that an action or a send is waiting.
    ops_queued: Arc<Notify>,
    draft_saved: Arc<Notify>,
    smtp: Arc<dyn SmtpSender>,
}

/// What the mailbox holds on this Mac; see [`MailService::storage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Storage {
    pub kept: Kept,
    pub database_bytes: u64,
    /// Downloaded mails and their attachments.
    pub mail_bytes: u64,
}

/// The size of the files in `dir`, at any depth; 0 for what cannot be read.
fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Which version of a mail to show; see [`MailService::translate_message`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Show {
    pub plain: bool,
    pub images: bool,
    /// The quoted history too.
    pub quotes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translated {
    pub subject: String,
    pub body: Rendered,
}

/// `~/Library/Application Support/mailclient`. On Linux
/// `$XDG_DATA_HOME/mailclient`, which is `~/.local/share/mailclient` if unset.
pub fn default_data_dir() -> Result<PathBuf> {
    #[cfg(not(target_os = "macos"))]
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)
        // The specification: a relative path is to be ignored.
        && dir.is_absolute()
    {
        return Ok(dir.join("mailclient"));
    }
    let home =
        std::env::var_os("HOME").ok_or_else(|| CoreError::Parse("HOME is not set".into()))?;
    let data = if cfg!(target_os = "macos") {
        "Library/Application Support/mailclient"
    } else {
        ".local/share/mailclient"
    };
    Ok(PathBuf::from(home).join(data))
}

fn signs_in_with_password(store: &Store) -> Result<bool> {
    Ok(store.kv_get(SIGN_IN_KEY)?.as_deref() == Some(APP_PASSWORD))
}

fn provider(store: &Store) -> Result<Provider> {
    Ok(match store.kv_get(SIGN_IN_KEY)?.as_deref() {
        Some(MICROSOFT) => Provider::Microsoft,
        _ => Provider::Google,
    })
}

fn microsoft_client(store: &Store) -> Result<Option<MicrosoftClient>> {
    let tenant = store.kv_get(MICROSOFT_TENANT_KEY)?;
    Ok(store
        .kv_get(MICROSOFT_CLIENT_KEY)?
        .map(|id| MicrosoftClient {
            id,
            tenant: tenant.filter(|t| !t.is_empty()),
        }))
}

/// [`accounts::holder`], but not an account at the other provider: its mail
/// has other ids, and would be taken for deleted.
fn same_provider(
    data_dir: &Path,
    account: Option<AccountNo>,
    email: &str,
    wanted: Provider,
) -> Result<Option<(AccountNo, String)>> {
    let found = accounts::holder(data_dir, account, email)?;
    if let Some((number, stored)) = &found {
        let store = Store::open(&number.folder(data_dir).join("mail.db"))?;
        // A mailbox nobody has signed in to yet has no provider.
        let used =
            store.kv_get(SIGN_IN_KEY)?.is_some() || store.kv_get(CLIENT_SECRET_KEY)?.is_some();
        if used && provider(&store)? != wanted {
            return Err(AuthError::OtherProvider(stored.clone()).into());
        }
    }
    Ok(found)
}

/// The account for `email`, new or not, and its folder. The provider knows
/// the right spelling of the address.
fn take_as_spelled(
    data_dir: &Path,
    account: Option<AccountNo>,
    email: &str,
) -> Result<(AccountNo, PathBuf)> {
    let (number, stored) = accounts::take(data_dir, account, email)?;
    let folder = number.folder(data_dir);
    if stored != email {
        let mut store = Store::open(&folder.join("mail.db"))?;
        if let Some((acct, _)) = store.first_account()? {
            store.rename_account(acct, email)?;
        }
    }
    Ok((number, folder))
}

/// Best effort: the window says what it waits for.
fn open_browser(url: &reqwest::Url) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = std::process::Command::new(opener);
    command.arg(url.as_str());
    // On Linux it can last as long as the browser, and the answer of the
    // browser is waited for meanwhile.
    std::thread::spawn(move || command.status());
}

/// A typed address, as an account is stored.
fn typed_address(typed: &str) -> Result<String> {
    let typed = typed.trim();
    if !typed.is_ascii() || typed.parse::<lettre::Address>().is_err() {
        return Err(AuthError::NotAnAddress.into());
    }
    Ok(typed.to_ascii_lowercase())
}

impl MailService<Session> {
    /// Opens the service for account `number` of `data_dir`.
    pub fn open_account(data_dir: &Path, number: AccountNo) -> Result<Self> {
        Ok(Self::open(&number.folder(data_dir))?.with_number(number))
    }

    /// Opens the service for the signed-in account.
    pub fn open(data_dir: &Path) -> Result<Self> {
        let store = Store::open(&data_dir.join("mail.db"))?;
        let (_, email) = store.first_account()?.ok_or(AuthError::InvalidGrant)?;
        let secrets = Arc::new(KeychainStore::new()?);
        if provider(&store)? == Provider::Microsoft {
            let client = microsoft_client(&store)?.ok_or(AuthError::InvalidGrant)?;
            drop(store);
            let client = OAuthClient::microsoft(&client.id, client.tenant.as_deref())?;
            let tokens = TokenManager::new(client, secrets, &email);
            return Self::for_microsoft(data_dir, &email, tokens);
        }
        let login = if signs_in_with_password(&store)? {
            let email = email.clone();
            Login::AppPassword { secrets, email }
        } else {
            let client = store
                .kv_get(CLIENT_SECRET_KEY)?
                .ok_or(AuthError::InvalidGrant)?;
            let client = OAuthClient::from_file(Path::new(&client))?;
            TokenManager::new(client, secrets, &email).into()
        };
        drop(store);
        Self::for_gmail(data_dir, &email, login)
    }

    /// Browser sign-in. Keeps the refresh token in the Keychain and
    /// remembers the account Google reports and the client secret path.
    ///
    /// An address that `data_dir` does not hold yet becomes a new account;
    /// with `account`, only the address of that one is taken.
    pub async fn login(
        data_dir: &Path,
        account: Option<AccountNo>,
        client_secret: &Path,
    ) -> Result<Self> {
        let client_secret = std::path::absolute(client_secret)?;
        let tm = TokenManager::sign_in(
            OAuthClient::from_file(&client_secret)?,
            Arc::new(KeychainStore::new()?),
            open_browser,
            |email| same_provider(data_dir, account, email, Provider::Google).map(drop),
        )
        .await?;
        let email = tm.email().to_owned();
        let (number, folder) = take_as_spelled(data_dir, account, &email)?;
        let svc = Self::for_gmail(&folder, &email, tm.into())?.with_number(number);
        {
            let mut store = svc.lock();
            store.kv_set(CLIENT_SECRET_KEY, &client_secret.to_string_lossy())?;
            store.kv_set(SIGN_IN_KEY, "google")?;
        }
        Ok(svc)
    }

    /// Sign-in with an app password. Only one that Gmail accepts is kept (in
    /// the Keychain). `account` is as for [`MailService::login`].
    pub async fn login_app_password(
        data_dir: &Path,
        account: Option<AccountNo>,
        email: &str,
        typed: &str,
    ) -> Result<Self> {
        let password = AppPassword::parse(typed)?;
        let email = typed_address(email)?;
        // The spelling already stored stays.
        let email = match same_provider(data_dir, account, &email, Provider::Google)? {
            Some((_, stored)) => stored,
            None => email,
        };
        let secrets = Arc::new(KeychainStore::new()?);
        GmailSession::connect_with(&email, password.credential())
            .await
            .map_err(|e| match e {
                CoreError::Io(io) => AuthError::Network(io.to_string()).into(),
                e => e,
            })?;
        password.store(secrets.as_ref(), &email)?;
        let (number, _) = accounts::take(data_dir, account, &email)?;
        let login = Login::AppPassword {
            secrets,
            email: email.clone(),
        };
        let svc = Self::for_gmail(&number.folder(data_dir), &email, login)?.with_number(number);
        svc.lock().kv_set(SIGN_IN_KEY, APP_PASSWORD)?;
        Ok(svc)
    }

    fn for_gmail(data_dir: &Path, email: &str, login: Login) -> Result<Self> {
        let login = Arc::new(login);
        let email = email.to_owned();
        let smtp = Arc::new(GmailSmtp::new(login.clone(), email.clone()));
        Ok(Self::with_connector(data_dir, &email.clone(), move || {
            let (login, email) = (login.clone(), email.clone());
            async move {
                let session = GmailSession::connect(&email, &login).await?;
                Ok(Session::Gmail(Box::new(session)))
            }
        })?
        .with_smtp(smtp))
    }

    /// Browser sign-in at Microsoft with the app registration `client`, which
    /// is remembered. `account` is as for [`MailService::login`].
    pub async fn login_microsoft(
        data_dir: &Path,
        account: Option<AccountNo>,
        client: &MicrosoftClient,
    ) -> Result<Self> {
        let tm = TokenManager::sign_in(
            OAuthClient::microsoft(&client.id, client.tenant.as_deref())?,
            Arc::new(KeychainStore::new()?),
            open_browser,
            |email| same_provider(data_dir, account, email, Provider::Microsoft).map(drop),
        )
        .await?;
        let email = tm.email().to_owned();
        let (number, folder) = take_as_spelled(data_dir, account, &email)?;
        let svc = Self::for_microsoft(&folder, &email, tm)?.with_number(number);
        {
            let mut store = svc.lock();
            store.kv_set(MICROSOFT_CLIENT_KEY, client.id.trim())?;
            let tenant = client.tenant.as_deref().unwrap_or_default();
            store.kv_set(MICROSOFT_TENANT_KEY, tenant.trim())?;
            store.kv_set(SIGN_IN_KEY, MICROSOFT)?;
        }
        Ok(svc)
    }

    fn for_microsoft(data_dir: &Path, email: &str, tokens: TokenManager) -> Result<Self> {
        private_dir(data_dir)?;
        let mailbox = Mailbox::open(data_dir, Arc::new(tokens))?;
        let sender = Arc::new(GraphSender::new(mailbox.clone()));
        Ok(Self::with_connector(data_dir, email, move || {
            let mailbox = mailbox.clone();
            async move { Ok(Session::Microsoft(GraphSession::connect(mailbox).await?)) }
        })?
        .with_smtp(sender))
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
        private_dir(data_dir)?;
        let mut store = Store::open(&data_dir.join("mail.db"))?;
        let acct = store.ensure_account(email)?;
        Ok(MailService {
            data_dir: data_dir.to_path_buf(),
            number: AccountNo::FIRST,
            acct,
            email: email.to_owned(),
            store: Mutex::new(store),
            blobs: BlobStore::new(data_dir.join("blobs")),
            remote_blobs: BlobStore::new(data_dir.join("remote")),
            bus: EventBus::new(),
            connect: Arc::new(connect),
            on_demand: tokio::sync::Mutex::new(None),
            cfg: SchedulerConfig::default(),
            remote: RemoteFetcher::new(),
            remote_ok: Default::default(),
            opened: Default::default(),
            always_images: AtomicBool::new(false),
            ops_queued: Arc::new(Notify::new()),
            draft_saved: Arc::new(Notify::new()),
            smtp: Arc::new(NoSmtp),
        })
    }

    /// Sends mail through `smtp` (tests use a fake server).
    pub fn with_smtp(mut self, smtp: Arc<dyn SmtpSender>) -> Self {
        self.smtp = smtp;
        self
    }

    /// Says which account this is; without it, the first.
    pub fn with_number(mut self, number: AccountNo) -> Self {
        self.number = number;
        self
    }

    pub fn number(&self) -> AccountNo {
        self.number
    }

    /// The row id of the account in its own database.
    pub fn account(&self) -> AccountId {
        self.acct
    }

    /// The app registration that the account signs in with, if it is at
    /// Microsoft.
    pub fn microsoft_client(&self) -> Result<Option<MicrosoftClient>> {
        let store = self.lock();
        match provider(&store)? {
            Provider::Microsoft => microsoft_client(&store),
            Provider::Google => Ok(None),
        }
    }

    /// Whether the account signs in with an app password, not with Google.
    pub fn uses_app_password(&self) -> Result<bool> {
        signs_in_with_password(&self.lock())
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
        // Old snippets and search entries are repaired beside the sync, so
        // neither waits.
        let mut repair_store = Store::open(&self.db_path())?;
        let (blobs, bus) = (self.blobs.clone(), self.bus.clone());
        std::thread::spawn(move || {
            // After an error the next start tries again.
            if let Err(e) = repair::rebuild_body_text(&mut repair_store, &blobs, &bus) {
                tracing::warn!(class = e.class(), "body text repair stopped");
            }
        });
        Ok(Scheduler::spawn(
            self.cfg.clone(),
            self.acct,
            move || connect.connect(),
            store,
            self.blobs.clone(),
            self.bus.clone(),
            self.ops_queued.clone(),
            Outbound {
                smtp: self.smtp.clone(),
                from: self.email.clone(),
                draft_saved: self.draft_saved.clone(),
            },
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
                let now = unix_now();
                let smtp = self.smtp.as_ref();
                outbox::send_due(
                    conn,
                    smtp,
                    &mut store,
                    &self.blobs,
                    self.acct,
                    &self.email,
                    &self.bus,
                    now,
                )
                .await?;
                ops::drain(conn, &mut store, self.acct, &self.bus, now).await?;
                let synced = SpecialUse::SYNCED.map(SpecialUse::attr);
                if !store.initial_sync_done(self.acct, &synced)? {
                    initial::run(conn, &mut store, self.acct, self.cfg.initial_window).await?;
                }
                incremental::shallow(conn, &mut store, self.acct).await
            })
            .await?;
        store.remove_unused_blobs(&self.blobs)?;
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

    /// See [`Store::list_unread_threads`].
    pub fn list_unread_threads(
        &self,
        view: View,
        keep: &[u64],
        after: Option<ThreadCursor>,
        limit: u32,
    ) -> Result<Vec<ThreadSummary>> {
        self.lock()
            .list_unread_threads(self.acct, view, keep, after, limit)
    }

    pub fn unread_threads(&self, view: View) -> Result<u32> {
        self.lock().unread_threads(self.acct, view)
    }

    /// The headers of new mail ([`CoreEvent::NewMail`]), oldest first.
    /// Messages that have left the Inbox are left out.
    pub fn inbox_messages(&self, gm_msgids: &[u64]) -> Result<Vec<InboxMessage>> {
        self.lock().inbox_messages(self.acct, gm_msgids)
    }

    /// Those of `thrids` that have an unread message in `view`.
    pub fn unread_of(&self, view: View, thrids: &[u64]) -> Result<Vec<u64>> {
        self.lock().unread_of(self.acct, view, thrids)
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

    /// Puts a star on one message or takes it off.
    pub fn star(&self, gm_msgid: u64, on: bool) -> Result<()> {
        let applied = self.lock().apply_star(self.acct, gm_msgid, on)?;
        self.announce(applied);
        Ok(())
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
        if let Some(opened) = self.opened(gm_msgid) {
            return Ok(opened.parsed.clone());
        }
        let (state, blob, location) = {
            let st = self.lock();
            (
                st.body_state(self.acct, gm_msgid)?,
                st.raw_blob(self.acct, gm_msgid)?,
                st.message_location(self.acct, gm_msgid)?,
            )
        };
        if let (BodyState::Ready | BodyState::Failed, Some(h)) = (state, &blob) {
            match self.blobs.get(h) {
                Ok(raw) => return Ok(mime::parse(&raw)),
                // The file is gone: Gmail still has the mail.
                Err(CoreError::NotFound) => {}
                Err(e) => return Err(e),
            }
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
    /// An encrypted mail that a card opened shows what was in it.
    pub fn cached_body(&self, gm_msgid: u64) -> Result<Option<ParsedMessage>> {
        if let Some(opened) = self.opened(gm_msgid) {
            return Ok(Some(opened.parsed.clone()));
        }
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
    /// Remote images load when the user asked (`show_images`), always wants
    /// them, or allows the sender and Gmail authenticated it; never in spam.
    pub fn render_message(
        &self,
        gm_msgid: u64,
        plain: bool,
        show_images: bool,
    ) -> Result<Option<Rendered>> {
        let Some(parsed) = self.cached_body(gm_msgid)? else {
            return Ok(None);
        };
        let remote = self.gate_images(gm_msgid, show_images)?;
        let opts = RenderOpts { plain, remote };
        Ok(Some(render::render(
            &parsed,
            InAccount::new(self.number, gm_msgid),
            &opts,
        )))
    }

    fn image_policy(&self, gm_msgid: u64, show_images: bool) -> Result<RemotePolicy> {
        let wanted = show_images
            || self.always_images.load(Ordering::Relaxed)
            || self.sender_trusted(gm_msgid)?;
        // An encrypted mail that was tampered with can send its own text away
        // in the address of an image (EFAIL).
        let allowed = wanted && !self.in_spam(gm_msgid)? && self.opened(gm_msgid).is_none();
        Ok(if allowed {
            RemotePolicy::Allow
        } else {
            RemotePolicy::Block
        })
    }

    /// Opens or closes the way of a mail to its remote images. For the page
    /// that is shown now: [`Self::translate_message`] only prepares one.
    pub fn gate_images(&self, gm_msgid: u64, show_images: bool) -> Result<RemotePolicy> {
        let policy = self.image_policy(gm_msgid, show_images)?;
        let mut ok = self.remote_ok.lock().unwrap();
        if policy == RemotePolicy::Allow {
            ok.entry(gm_msgid)
                .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(REMOTE_IMAGES_AT_ONCE)));
        } else {
            ok.remove(&gm_msgid);
        }
        Ok(policy)
    }

    /// The language of a downloaded mail; `None` when it is not clear.
    /// An encrypted mail is not translated: translations are stored.
    pub fn message_language(&self, gm_msgid: u64) -> Result<Option<String>> {
        if self.opened(gm_msgid).is_some() {
            return Ok(None);
        }
        Ok(self
            .cached_body(gm_msgid)?
            .and_then(|parsed| translate::language(&parsed)))
    }

    /// [`Self::render_message`] and the subject, translated with `translate`.
    /// Only what is not in the database yet is asked for, and then kept.
    /// `None` until the body is downloaded. May take seconds.
    pub fn translate_message(
        &self,
        gm_msgid: u64,
        show: Show,
        (source, target): (&str, &str),
        translate: &mut Translate,
    ) -> Result<Option<Outcome<Translated>>> {
        if self.opened(gm_msgid).is_some() {
            return Ok(None);
        }
        let Some(parsed) = self.cached_body(gm_msgid)? else {
            return Ok(None);
        };
        let subject = self.get_message(gm_msgid)?.subject;
        let opts = RenderOpts {
            plain: show.plain,
            remote: self.image_policy(gm_msgid, show.images)?,
        };
        let version = translate::VERSION;
        let kept = self
            .lock()
            .translation(self.acct, gm_msgid, source, target, version)?;
        let mut known = kept.unwrap_or_default();
        let before = known.len();
        // Without the store: this waits for the translator.
        let subject = match render::translated_line(&subject, &mut known, translate)? {
            Outcome::Done(subject) => subject,
            Outcome::Stopped(why) => return Ok(Some(Outcome::Stopped(why))),
        };
        let body = render::render_translated(
            &parsed,
            InAccount::new(self.number, gm_msgid),
            &opts,
            show.quotes,
            &mut known,
            translate,
        )?;
        let body = match body {
            Outcome::Done(body) => body,
            Outcome::Stopped(why) => return Ok(Some(Outcome::Stopped(why))),
        };
        if known.len() > before {
            self.lock()
                .save_translation(self.acct, gm_msgid, source, target, version, &known)?;
        }
        Ok(Some(Outcome::Done(Translated { subject, body })))
    }

    /// The summary of a mail that was made with `options` and kept.
    pub fn kept_summary(&self, gm_msgid: u64, options: summary::Options) -> Result<Option<String>> {
        self.lock().summary(self.acct, gm_msgid, options.version())
    }

    /// What to ask the model about a mail; `None` when it gets no summary.
    /// One in spam gets none: a summary would make it look serious.
    /// `text` is what its reader sees; see [`summary::request`].
    pub fn summary_request(
        &self,
        gm_msgid: u64,
        text: &str,
        options: summary::Options,
    ) -> Result<Option<summary::Request>> {
        let mail = self.get_message(gm_msgid)?;
        let draft = mail.labels.iter().any(|l| l == "\\Draft");
        // Summaries are stored, and the text of an encrypted mail is not.
        if draft || self.in_spam(gm_msgid)? || self.opened(gm_msgid).is_some() {
            return Ok(None);
        }
        Ok(summary::request(
            &mail.from.raw,
            &mail.subject,
            text,
            options,
        ))
    }

    /// Whether [`Self::summary_request`] will probably have something to ask,
    /// before a window has shown the mail: only for keeping a place free, as
    /// `parsed` can hold text that its reader does not see.
    pub fn expects_summary(
        &self,
        gm_msgid: u64,
        parsed: &ParsedMessage,
        options: summary::Options,
    ) -> Result<bool> {
        let text = render::reading_text(parsed);
        Ok(self.summary_request(gm_msgid, &text, options)?.is_some())
    }

    /// The summary of a mail, kept or made now with `summarize`. `None` when
    /// it gets none. May take seconds.
    pub fn summarize_message(
        &self,
        gm_msgid: u64,
        text: &str,
        options: summary::Options,
        summarize: &mut dyn FnMut(&summary::Request) -> Result<Outcome<String>>,
    ) -> Result<Option<String>> {
        if let Some(kept) = self.kept_summary(gm_msgid, options)? {
            return Ok(Some(kept));
        }
        let Some(request) = self.summary_request(gm_msgid, text, options)? else {
            return Ok(None);
        };
        // Without the store: this waits for the model.
        let Outcome::Done(answer) = summarize(&request)? else {
            return Ok(None);
        };
        let Some(text) = summary::tidy(&answer, options) else {
            return Ok(None);
        };
        self.lock()
            .save_summary(self.acct, gm_msgid, options.version(), &text)?;
        Ok(Some(text))
    }

    /// A mail and its text, for the user's own commands. Downloads the body
    /// if needed.
    pub async fn message_text(&self, gm_msgid: u64) -> Result<(MessageSummary, String)> {
        let parsed = self.get_message_body(gm_msgid).await?;
        let text = match (parsed.text, parsed.html) {
            (Some(text), _) if !text.trim().is_empty() => text,
            (_, Some(html)) => {
                let html = render::open_noscript(&html);
                mail_text(&render::cleaner(&html).clean(&html).to_string(), 100)
                    .map_err(|_| CoreError::Parse("html of a mail".into()))?
            }
            (text, None) => text.unwrap_or_default(),
        };
        Ok((self.get_message(gm_msgid)?, text))
    }

    /// One attachment or inline part of a downloaded message.
    pub fn attachment(&self, gm_msgid: u64, idx: u32) -> Result<(PartInfo, Vec<u8>)> {
        let raw = match self.opened(gm_msgid) {
            Some(opened) => opened.entity.clone(),
            None => self.raw(gm_msgid)?,
        };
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

    /// The addresses and domains whose images always show, in order.
    pub fn allowed_senders(&self) -> Result<Vec<String>> {
        self.lock().allowed_senders(self.acct)
    }

    /// Takes back [`Self::allow_sender`].
    pub fn forget_sender(&self, sender_or_domain: &str) -> Result<()> {
        self.lock().forget_sender(self.acct, sender_or_domain)
    }

    /// Whether remote images load without asking, from every sender.
    pub fn always_show_images(&self, always: bool) {
        self.always_images.store(always, Ordering::Relaxed);
    }

    /// How much the mailbox holds on this Mac. Looks at every file: not for
    /// the main thread.
    pub fn storage(&self) -> Result<Storage> {
        let kept = self.lock().kept()?;
        let file = |name: &str| std::fs::metadata(self.data_dir.join(name)).map_or(0, |m| m.len());
        Ok(Storage {
            kept,
            database_bytes: file("mail.db") + file("mail.db-wal"),
            mail_bytes: dir_bytes(&self.data_dir.join("blobs")),
        })
    }

    /// Deletes the cached remote images; they load again when needed.
    pub fn clear_images(&self) -> Result<()> {
        let unused = self.lock().remote_cache_clear()?;
        self.remove_images(&unused);
        Ok(())
    }

    /// Deletes the kept summaries; they are made again when needed.
    pub fn clear_summaries(&self) -> Result<()> {
        self.lock().clear_summaries()
    }

    /// Deletes the kept translations; they are made again when needed.
    pub fn clear_translations(&self) -> Result<()> {
        self.lock().clear_translations()
    }

    fn remove_images(&self, unused: &[BlobHash]) {
        for u in unused {
            // Best effort: a blob left behind is only wasted space.
            let _ = self.remote_blobs.remove(u);
        }
    }

    /// Image `n` of the message's proxied remote images, from the cache or
    /// fetched now. Refused for spam.
    pub async fn remote_image(&self, gm_msgid: u64, n: u32) -> Result<(String, Vec<u8>)> {
        if self.in_spam(gm_msgid)? {
            return Err(CoreError::Refused("remote content in spam".into()));
        }
        if self.opened(gm_msgid).is_some() {
            return Err(CoreError::Refused(
                "remote content in an encrypted mail".into(),
            ));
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
            match self.remote_blobs.get(&h) {
                Ok(bytes) => return Ok((mime, bytes)),
                // Its blob went in a trim meanwhile, or an older build
                // cached it elsewhere: fetch it again.
                Err(CoreError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        let (mime, bytes) = self.remote.fetch_image(&url).await?;
        self.cache_remote(&url, &mime, &bytes, REMOTE_CACHE_MAX_BYTES)?;
        Ok((mime, bytes))
    }

    /// Caches a fetched image, then drops the oldest ones over `max_bytes`.
    fn cache_remote(&self, url: &str, mime: &str, bytes: &[u8], max_bytes: u64) -> Result<()> {
        let h = self.remote_blobs.put(bytes)?;
        let unused = {
            let mut st = self.lock();
            st.remote_cache_put(url, mime, &h, bytes.len() as u64)?;
            st.remote_cache_trim(max_bytes)?
        };
        self.remove_images(&unused);
        Ok(())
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
            problem: None,
        })
    }

    /// Actions and sends that have not reached Gmail; see
    /// [`Store::unfinished`].
    pub fn unfinished(&self) -> Result<Vec<Unfinished>> {
        self.lock().unfinished(self.acct)
    }

    // ---- Compose ----

    /// Saves a draft, stamped with the current time, and schedules its
    /// upload to Gmail. See [`Store::save_draft`] for when the returned ID is
    /// a new one.
    pub fn save_draft(&self, mut draft: Draft) -> Result<SavedDraft> {
        draft.updated_at = unix_now();
        let saved = self.lock().save_draft(self.acct, &draft)?;
        self.draft_saved.notify_one();
        Ok(saved)
    }

    /// The draft's panel closed: upload it now instead of after the pause.
    pub fn draft_closed(&self, id: DraftId) -> Result<()> {
        self.lock().upload_draft_now(self.acct, id, unix_now())?;
        self.draft_saved.notify_one();
        Ok(())
    }

    pub fn draft_sync(&self, id: DraftId) -> Result<DraftSync> {
        self.lock().draft_sync(self.acct, id)
    }

    /// Stores a pasted image for a draft's text. The bytes decide the type;
    /// anything but PNG, JPEG, GIF and WebP is refused.
    pub fn add_inline_image(&self, bytes: &[u8]) -> Result<AttachmentRef> {
        let kind = mime::image_type(bytes)
            .ok_or_else(|| CoreError::Refused("not a PNG, JPEG, GIF or WebP image".into()))?;
        if bytes.len() > MAX_SEND_BYTES {
            return Err(ComposeError::TooLarge { bytes: bytes.len() }.into());
        }
        Ok(AttachmentRef {
            blob: self.blobs.put(bytes)?,
            name: format!("image.{kind}"),
            mime: format!("image/{kind}"),
            size: bytes.len() as u64,
            content_id: Some(format!("{}@roligmail", random_hex())),
        })
    }

    /// An inline image of a draft, for its panel.
    pub fn draft_image(&self, id: DraftId, content_id: &str) -> Result<(String, Vec<u8>)> {
        let draft = self.get_draft(id)?.ok_or(CoreError::NotFound)?;
        let img = draft
            .attachments
            .into_iter()
            .find(|a| a.content_id.as_deref() == Some(content_id) && a.mime.starts_with("image/"))
            .ok_or(CoreError::NotFound)?;
        Ok((img.mime, self.blobs.get(&img.blob)?))
    }

    /// The draft to edit for a message with the `\Draft` label, if it was
    /// read already.
    pub fn draft_of_message(&self, gm_msgid: u64) -> Result<Option<DraftId>> {
        self.lock().draft_of_message(self.acct, gm_msgid)
    }

    pub fn get_draft(&self, id: DraftId) -> Result<Option<Draft>> {
        self.lock().get_draft(self.acct, id)
    }

    /// Drafts not waiting in the outbox, newest first.
    pub fn list_drafts(&self) -> Result<Vec<Draft>> {
        self.lock().list_drafts(self.acct)
    }

    /// Deletes a draft; its Gmail copy goes to Trash. `rev` is the revision
    /// the user saw: a newer one from Gmail is not deleted.
    pub fn discard_draft(&self, id: DraftId, rev: i64) -> Result<()> {
        self.lock().delete_draft(self.acct, id, rev)?;
        self.draft_saved.notify_one();
        Ok(())
    }

    /// Moves a new mail to the account `to`, with its files, and returns it as
    /// it is there. `rev` is the revision the user saw. After an error it is
    /// still here, and only here. An answer is not moved: it belongs to the
    /// account that got the mail.
    pub fn move_draft(&self, id: DraftId, rev: i64, to: &Self) -> Result<Draft> {
        let draft = self.get_draft(id)?.ok_or(CoreError::NotFound)?;
        if draft.rev != rev {
            return Err(ComposeError::Changed.into());
        }
        if draft.kind != DraftKind::New || draft.in_reply_to.is_some() {
            return Err(CoreError::Refused(
                "an answer is sent from the account that got the mail".into(),
            ));
        }
        for file in &draft.attachments {
            to.blobs.put(&self.blobs.get(&file.blob)?)?;
        }
        let saved = to.save_draft(Draft {
            id: None,
            rev: 0,
            // An address of the old account.
            from: None,
            ..draft
        })?;
        if let Err(e) = self.discard_draft(id, rev) {
            // In both accounts it could go out twice.
            to.discard_draft(saved.id, saved.rev)?;
            return Err(e);
        }
        to.get_draft(saved.id)?.ok_or(CoreError::NotFound)
    }

    /// A reply (or reply all) draft, not yet saved. The original body is
    /// downloaded first if it is not cached. `tz_offset_secs` is the local
    /// UTC offset for the quote line.
    pub async fn new_reply(&self, gm_msgid: u64, all: bool, tz_offset_secs: i32) -> Result<Draft> {
        let (orig, _) = self.original(gm_msgid).await?;
        Ok(Draft {
            encrypt: self.opened(gm_msgid).is_some(),
            ..prefill::reply(&orig, &self.email, all, tz_offset_secs)
        })
    }

    /// A forward draft carrying the original attachments and the images its
    /// HTML shows by `cid:`, not yet saved.
    /// Fails if the original cannot be downloaded: a forward without its
    /// attachments must not be offered.
    pub async fn new_forward(&self, gm_msgid: u64, tz_offset_secs: i32) -> Result<Draft> {
        let (mut orig, raw) = self.original(gm_msgid).await?;
        let parsed = mime::parse(&raw);
        let (html, cids) = parsed.html.as_deref().map(prefill::clean_with_cids).unzip();
        orig.html = html;
        let mut draft = prefill::forward(&orig, tz_offset_secs);
        draft.encrypt = self.opened(gm_msgid).is_some();
        draft.attachments =
            import::attachments(&raw, parsed.parts, &cids.unwrap_or_default(), &self.blobs)?;
        Ok(draft)
    }

    /// What prefill needs, and the message with its attachments.
    async fn original(&self, gm_msgid: u64) -> Result<(Original, Vec<u8>)> {
        let parsed = self.get_message_body(gm_msgid).await?;
        let raw = self.raw(gm_msgid)?;
        let m = self.get_message(gm_msgid)?;
        let hdr = mail_parser::MessageParser::default().parse_headers(&raw);
        let id = |s: &str| format!("<{s}>");
        let (reply_to, message_id, references) = match &hdr {
            Some(h) => (
                h.reply_to()
                    .and_then(|a| a.first())
                    .and_then(|a| a.address())
                    .map(|a| a.to_owned()),
                h.message_id().map(id),
                h.references().map(|r| {
                    (0..r.len())
                        .filter_map(|i| r.get(i))
                        .map(id)
                        .collect::<Vec<_>>()
                        .join(" ")
                }),
            ),
            None => (None, None, None),
        };
        // From the headers, not the row: rows synced before the sender
        // fields existed have no address.
        let sender = hdr
            .as_ref()
            .and_then(trusted_sender)
            .map(|(name, addr)| match name {
                Some(name) => format!("{name} <{addr}>"),
                None => addr,
            });
        let orig = Original {
            gm_msgid,
            from: sender.clone().unwrap_or(m.from.raw),
            sender,
            reply_to,
            to: m.to,
            cc: m.cc,
            subject: m.subject,
            date: m.date,
            message_id,
            references: references.filter(|r| !r.is_empty()),
            html: parsed.html.as_deref().map(prefill::clean_quoted),
            text: parsed.text,
        };
        let content = self.opened(gm_msgid).map(|o| o.entity.clone());
        Ok((orig, content.unwrap_or(raw)))
    }

    /// Reads files into the blob store. Bytes never cross the UI bridge:
    /// the UI passes paths.
    pub fn attach_files(&self, paths: Vec<PathBuf>) -> Result<Vec<AttachmentRef>> {
        paths
            .iter()
            .map(|p| {
                let bytes = std::fs::read(p)?;
                Ok(AttachmentRef {
                    blob: self.blobs.put(&bytes)?,
                    name: p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "attachment".into()),
                    mime: mime_of(p).into(),
                    size: bytes.len() as u64,
                    content_id: None,
                })
            })
            .collect()
    }

    /// Builds the message and queues it to go out after `undo_secs`.
    /// A draft that cannot be sent (no recipient, bad address, too large)
    /// fails here, before anything is queued, as does one already queued.
    /// `rev` is the revision the user saw: if Gmail's version replaced it,
    /// nothing is queued. `again` says the user knows that the draft was sent
    /// or deleted in Gmail and wants to send it all the same.
    /// A draft to be signed or encrypted needs [`Self::send_with`].
    pub fn send(&self, id: DraftId, rev: i64, again: bool, undo_secs: i64) -> Result<OutboxId> {
        self.send_with(id, rev, again, undo_secs, None)
    }

    /// [`Self::send`] with the card of the user, for S/MIME. May wait for the
    /// card.
    pub fn send_with(
        &self,
        id: DraftId,
        rev: i64,
        again: bool,
        undo_secs: i64,
        key: Option<&CardKey<'_>>,
    ) -> Result<OutboxId> {
        let draft = self.get_draft(id)?.ok_or(CoreError::NotFound)?;
        if draft.rev != rev {
            return Err(ComposeError::Changed.into());
        }
        if draft.removed && !again {
            return Err(ComposeError::Removed.into());
        }
        let now = unix_now();
        let from = self.lock().sender_address(self.acct, &self.email)?;
        let mut built = build(&draft, &from, &self.blobs, now)?;
        self.secure(&draft, &from, &mut built, key, now)?;
        if built.raw.len() > MAX_SEND_BYTES {
            return Err(ComposeError::TooLarge {
                bytes: built.raw.len(),
            }
            .into());
        }
        let raw = self.blobs.put(&built.raw)?;
        let out = {
            let mut store = self.lock();
            if again {
                store.allow_send(self.acct, id)?;
            }
            store.enqueue_send(self.acct, id, rev, &built, &raw, now + undo_secs)?
        };
        // The worker sets its timer for the end of the window.
        self.ops_queued.notify_one();
        self.bus.emit(CoreEvent::OutboxChanged);
        Ok(out)
    }

    /// Undo send: true if it was stopped in time and the draft is back.
    pub fn cancel_send(&self, id: OutboxId) -> Result<bool> {
        let stopped = self.lock().cancel_send(self.acct, id)?;
        if stopped {
            self.bus.emit(CoreEvent::OutboxChanged);
        }
        Ok(stopped)
    }

    /// Sends queued mail due by `now` (unix seconds) in the foreground.
    /// Returns how many reached Gmail.
    pub async fn send_due(&self, now: i64) -> Result<u32> {
        let mut store = Store::open(&self.db_path())?;
        self.with_conn(async |conn| {
            outbox::send_due(
                conn,
                self.smtp.as_ref(),
                &mut store,
                &self.blobs,
                self.acct,
                &self.email,
                &self.bus,
                now,
            )
            .await
        })
        .await
    }

    /// Addresses for the To/Cc/Bcc fields, most used first.
    pub fn address_suggestions(&self, prefix: &str, limit: u32) -> Result<Vec<String>> {
        self.lock()
            .address_suggestions(self.acct, &self.email, prefix, limit)
    }

    /// Runs `op` on the on-demand connection, connecting if needed. A
    /// failed or stalled operation drops the connection so the next call
    /// reconnects: after sleep or a network change the old one can be
    /// half-open and would otherwise hang every later call.
    async fn with_conn<T>(&self, op: impl AsyncFnOnce(&mut S) -> Result<T>) -> Result<T> {
        let timed_out = || CoreError::Imap("the mail server did not answer in time".into());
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

/// MIME type from the file extension; the common ones, else binary.
fn mime_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "ics" => "text/calendar",
        "json" => "application/json",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeImap;

    #[test]
    fn a_typed_address_is_checked() {
        assert_eq!(typed_address(" U@Example.com ").unwrap(), "u@example.com");
        for typed in [
            "",
            "u",
            "u@",
            "ü@example.com",
            "u@example.com\0x",
            "a b@example.com",
        ] {
            let e = typed_address(typed).unwrap_err();
            assert!(
                matches!(e, CoreError::Auth(AuthError::NotAnAddress)),
                "{typed:?}"
            );
        }
    }

    /// With an app password no Google client file is needed.
    #[test]
    fn the_mailbox_opens_with_the_sign_in_last_used() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("mail.db")).unwrap();
        store.ensure_account("u@example.com").unwrap();
        let open = || MailService::<Session>::open(dir.path());
        assert!(matches!(
            open().err().unwrap(),
            CoreError::Auth(AuthError::InvalidGrant)
        ));
        store.kv_set(SIGN_IN_KEY, APP_PASSWORD).unwrap();
        assert!(open().unwrap().uses_app_password().unwrap());
        store.kv_set(SIGN_IN_KEY, "google").unwrap();
        store.kv_set(CLIENT_SECRET_KEY, "/nonexistent").unwrap();
        assert!(matches!(open().err().unwrap(), CoreError::Io(_)));
    }

    /// The same image can be in the cache and attached to a draft. An
    /// attachment is in no table until the draft is saved.
    #[test]
    fn trimming_the_image_cache_keeps_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let svc = MailService::<FakeImap>::with_connector(dir.path(), "u@example.com", || async {
            Err(CoreError::NotFound)
        })
        .unwrap();
        let file = dir.path().join("logo.gif");
        std::fs::write(&file, b"GIF89a").unwrap();
        let attached = svc.attach_files(vec![file]).unwrap().remove(0);

        svc.cache_remote("https://a/logo.gif", "image/gif", b"GIF89a", 6)
            .unwrap();
        assert!(
            svc.lock()
                .remote_cached("https://a/logo.gif")
                .unwrap()
                .is_some()
        );
        svc.cache_remote("https://a/new.gif", "image/gif", b"GIF87a", 6)
            .unwrap();
        assert_eq!(
            svc.lock().remote_cached("https://a/logo.gif").unwrap(),
            None
        );

        assert_eq!(svc.blobs.get(&attached.blob).unwrap(), b"GIF89a");
    }
}
