//! The real Gmail IMAP session (TLS, XOAUTH2 or an app password).
//!
//! FETCH and SEARCH go through `run_command` + `read_response`, not the
//! typed fetch stream: only the parsed response carries `X-GM-THRID`
//! (spike S8), and it also shows us unsolicited responses.

use super::parse;
use super::patience::Patience;
use crate::auth::{Credential, Login};
use crate::gmail::{FlagUpdate, Idle, IdleOutcome, ImapOps, SelectInfo, SpecialUse};
use crate::store::{Flags, MessageMeta};
use crate::{AuthError, CoreError, Result};
use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::rfc4315::UidSetMember;
use async_imap::imap_proto::{
    AttributeValue, MailboxDatum, NameAttribute, Response, ResponseCode, Status,
};
use futures_util::TryStreamExt;
use socket2::{SockRef, TcpKeepalive};
use std::collections::HashMap;
use std::future::Future;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, crypto::aws_lc_rs};

const HOST: &str = "imap.gmail.com";
const PORT: u16 = 993;
/// TCP, TLS and sign-in together.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest silence of the server during a command.
const SILENCE_LIMIT: Duration = Duration::from_secs(60);
/// The same for an APPEND: its last megabytes can sit in the socket's send
/// buffer, and a slow line needs minutes for them.
const APPEND_SILENCE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Silence before the system probes the connection, and the time between
/// probes. An IDLE is silent for minutes, and a router that forgets the
/// connection in that time tells neither side: new mail would go unnoticed
/// until the next write fails.
const KEEPALIVE_AFTER: Duration = Duration::from_secs(60);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);
/// Capabilities sync depends on.
const REQUIRED_CAPS: [&str; 2] = ["X-GM-EXT-1", "CONDSTORE"];

const META_ITEMS: &str = "UID FLAGS INTERNALDATE RFC822.SIZE MODSEQ X-GM-MSGID X-GM-THRID X-GM-LABELS \
    BODY.PEEK[HEADER.FIELDS (SUBJECT FROM TO CC MESSAGE-ID IN-REPLY-TO REFERENCES)]";

type Session = async_imap::Session<Patience<TlsStream<TcpStream>>>;

/// A logged-in IMAP connection to Gmail.
pub struct GmailSession {
    /// `None` after an IDLE that could not be ended cleanly.
    session: Option<Session>,
    folders: HashMap<SpecialUse, String>,
}

/// Answers the server's one challenge with the SASL payload.
struct Sasl {
    payload: String,
    sent: bool,
}

impl async_imap::Authenticator for &mut Sasl {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        // On failure Gmail sends an error challenge; an empty reply ends
        // the exchange so the tagged NO comes back.
        if self.sent {
            return String::new();
        }
        self.sent = true;
        self.payload.clone()
    }
}

impl GmailSession {
    pub async fn connect(email: &str, login: &Login) -> Result<GmailSession> {
        Self::connect_with(email, login.credential().await?).await
    }

    /// Connects with a credential that is not stored (yet).
    pub async fn connect_with(email: &str, credential: Credential) -> Result<GmailSession> {
        timed(CONNECT_TIMEOUT, Self::sign_in(email, credential)).await?
    }

    async fn sign_in(email: &str, credential: Credential) -> Result<GmailSession> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("the provider has ciphers for these versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tcp = TcpStream::connect((HOST, PORT)).await?;
        keep_alive(&tcp)?;
        let name = ServerName::try_from(HOST).expect("valid host name");
        let tls = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await?;

        let mut client = async_imap::Client::new(Patience::new(tls, SILENCE_LIMIT));
        client
            .read_response()
            .await?
            .ok_or_else(|| CoreError::Imap("no greeting".into()))?;
        let mut session = authenticate(client, email, &credential).await?;

        let caps = session.capabilities().await.map_err(imap_err)?;
        for cap in REQUIRED_CAPS {
            if !caps.has_str(cap) {
                return Err(CoreError::Imap(format!("server lacks {cap}")));
            }
        }

        let names: Vec<_> = session
            .list(Some(""), Some("*"))
            .await
            .map_err(imap_err)?
            .try_collect()
            .await
            .map_err(imap_err)?;
        let mut folders = HashMap::new();
        for n in &names {
            for attr in n.attributes() {
                let special = match attr {
                    NameAttribute::All => SpecialUse::All,
                    NameAttribute::Junk => SpecialUse::Junk,
                    NameAttribute::Trash => SpecialUse::Trash,
                    NameAttribute::Drafts => SpecialUse::Drafts,
                    _ => continue,
                };
                folders.insert(special, n.name().to_owned());
            }
        }
        if !folders.contains_key(&SpecialUse::All) {
            return Err(CoreError::Imap("no \\All folder".into()));
        }
        Ok(GmailSession {
            session: Some(session),
            folders,
        })
    }

    fn conn(&mut self) -> Result<&mut Session> {
        self.session
            .as_mut()
            .ok_or_else(|| CoreError::Imap("connection lost".into()))
    }

    /// Gives the connection up after an I/O error. After a timeout the late
    /// answer would be read as that of the next command.
    fn or_drop<T>(&mut self, r: Result<T>) -> Result<T> {
        if matches!(r, Err(CoreError::Io(_))) {
            self.session = None;
        }
        r
    }

    /// Sends one command and hands every untagged response to `on` until
    /// the command completes. `verb` names the command in errors; the full
    /// command can hold search terms and is never put in an error.
    async fn command(
        &mut self,
        verb: &str,
        cmd: &str,
        mut on: impl FnMut(&Response<'_>),
    ) -> Result<()> {
        let sent = self.conn()?.run_command(cmd).await.map_err(imap_err);
        let id = self.or_drop(sent)?;
        loop {
            let read = self.conn()?.read_response().await;
            let resp = self
                .or_drop(read.map_err(CoreError::Io))?
                .ok_or_else(|| CoreError::Imap("connection closed".into()))?;
            match resp.parsed() {
                Response::Done {
                    tag,
                    status,
                    outcome,
                } if *tag == id => {
                    // The tagged OK can carry a response code (COPYUID).
                    on(resp.parsed());
                    if matches!(status, Status::Ok) {
                        return Ok(());
                    }
                    let info = outcome.information.as_deref().unwrap_or("");
                    return Err(no_or_bad(verb, matches!(status, Status::No), info));
                }
                other => on(other),
            }
        }
    }

    async fn uid_search(&mut self, verb: &str, cmd: &str) -> Result<Vec<u32>> {
        let mut uids = Vec::new();
        self.command(verb, cmd, |r| {
            if let Response::MailboxData(MailboxDatum::Search(found)) = r {
                uids.extend_from_slice(found);
            }
        })
        .await?;
        uids.sort_unstable();
        uids.dedup();
        Ok(uids)
    }
}

/// Error for a tagged NO or BAD. Gmail's temporary faults (and a NO on
/// most reading commands) are not the server refusing the request, so a retry
/// can still work; only a NO on `UID STORE`, `UID MOVE`, `UID EXPUNGE`,
/// `APPEND` or the download of a mail without such a sign is
/// [`CoreError::Rejected`].
fn no_or_bad(verb: &str, is_no: bool, info: &str) -> CoreError {
    let up = info.to_ascii_uppercase();
    // Response codes count only in brackets: "limit" in prose is not one.
    let temporary = [
        "[THROTTLED]",
        "[OVERQUOTA]",
        "[UNAVAILABLE]",
        "[LIMIT]",
        "[INUSE]",
        "[SERVERBUG]",
    ]
    .iter()
    .any(|code| up.contains(code))
        || up.contains("SYSTEM ERROR");
    if temporary {
        return CoreError::Throttled;
    }
    let final_no = [
        "UID STORE",
        "UID MOVE",
        "UID EXPUNGE",
        "APPEND",
        "UID FETCH BODY",
    ]
    .iter()
    .any(|w| verb.starts_with(w));
    if is_no && final_no {
        CoreError::Rejected(format!("{verb}: {info}"))
    } else {
        CoreError::Imap(format!(
            "{verb} failed: {}{info}",
            if is_no { "No " } else { "Bad " }
        ))
    }
}

/// Fails when `f` takes longer than `max`.
async fn authenticate<T>(
    client: async_imap::Client<T>,
    email: &str,
    credential: &Credential,
) -> Result<async_imap::Session<T>>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let mut sasl = Sasl {
        payload: credential.payload(email),
        sent: false,
    };
    client
        .authenticate(credential.mechanism(), &mut sasl)
        .await
        .map_err(|(e, _)| match (&e, credential) {
            (async_imap::error::Error::No(text), Credential::Password(_))
                if password_rejected(text) =>
            {
                AuthError::PasswordRejected.into()
            }
            _ => CoreError::Imap(format!("authentication failed: {e}")),
        })
}

/// Whether Gmail's refusal is about the password. Others, such as too many
/// connections, pass: asking for a new password would not help.
fn password_rejected(no: &str) -> bool {
    [
        "[AUTHENTICATIONFAILED]",
        "Invalid credentials",
        "Application-specific password required",
    ]
    .iter()
    .any(|s| no.contains(s))
}

async fn timed<T>(max: Duration, f: impl Future<Output = T>) -> Result<T> {
    tokio::time::timeout(max, f)
        .await
        .map_err(|_| CoreError::Imap("the server did not answer".into()))
}

/// The `X-GM-RAW` search key for a query in Gmail's own syntax.
fn gm_raw(query: &str) -> Result<String> {
    if !query.is_ascii() || query.contains(['\r', '\n']) {
        // Non-ASCII needs CHARSET UTF-8 with a literal; no caller needs
        // it yet.
        return Err(CoreError::Imap("X-GM-RAW query must be ASCII".into()));
    }
    let quoted = query.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("X-GM-RAW \"{quoted}\""))
}

/// `3,4,5` for a UID set.
fn uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// One label as an IMAP argument: system labels (`\Inbox`) as they are,
/// everything else as a quoted string.
fn label_arg(label: &str) -> Result<String> {
    if label.is_empty() || !label.is_ascii() || label.contains(['\r', '\n']) {
        return Err(CoreError::Imap("label must be non-empty ASCII".into()));
    }
    let system = label
        .strip_prefix('\\')
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric()));
    if system {
        Ok(label.to_owned())
    } else {
        Ok(format!(
            "\"{}\"",
            label.replace('\\', "\\\\").replace('"', "\\\"")
        ))
    }
}

fn flag_names(flags: Flags) -> Vec<&'static str> {
    [
        (Flags::SEEN, "\\Seen"),
        (Flags::FLAGGED, "\\Flagged"),
        (Flags::ANSWERED, "\\Answered"),
        (Flags::DRAFT, "\\Draft"),
    ]
    .into_iter()
    .filter(|(f, _)| flags.contains(*f))
    .map(|(_, n)| n)
    .collect()
}

fn expand(set: &[UidSetMember]) -> Vec<u32> {
    set.iter()
        .flat_map(|m| match m {
            UidSetMember::Uid(u) => *u..=*u,
            UidSetMember::UidRange(r) => r.clone(),
        })
        .collect()
}

impl GmailSession {
    /// `UID STORE <uids> <op> <items>`; returns the UIDs of the FETCH answers.
    async fn uid_store(&mut self, uids: &[u32], op: &str, items: &str) -> Result<Vec<u32>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let cmd = format!("UID STORE {} {op} ({items})", uid_set(uids));
        let mut answered = Vec::new();
        self.command("UID STORE", &cmd, |r| {
            if let Response::Fetch(_, attrs) = r {
                for a in attrs {
                    if let AttributeValue::Uid(u) = a {
                        answered.push(*u);
                    }
                }
            }
        })
        .await?;
        answered.sort_unstable();
        answered.dedup();
        Ok(answered)
    }
}

impl ImapOps for GmailSession {
    async fn select(&mut self, folder: SpecialUse) -> Result<SelectInfo> {
        let path = self
            .folders
            .get(&folder)
            .ok_or_else(|| CoreError::Imap(format!("no {} folder", folder.attr())))?
            .clone();
        let mb = self.conn()?.select_condstore(&path).await;
        let mb = self.or_drop(mb.map_err(imap_err))?;
        let missing = |what: &str| CoreError::Imap(format!("SELECT without {what}"));
        Ok(SelectInfo {
            uidvalidity: mb.uid_validity.ok_or_else(|| missing("UIDVALIDITY"))?,
            uidnext: mb.uid_next.ok_or_else(|| missing("UIDNEXT"))?,
            highestmodseq: mb.highest_modseq.ok_or_else(|| missing("HIGHESTMODSEQ"))?,
            exists: mb.exists,
        })
    }

    async fn fetch_meta(&mut self, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        let cmd = format!("UID FETCH {}:{} ({META_ITEMS})", uids.start(), uids.end());
        let mut out = Vec::new();
        self.command("UID FETCH", &cmd, |r| {
            if let Response::Fetch(_, attrs) = r
                && let Some(m) = parse::message_meta(attrs)
                && uids.contains(&m.uid)
            {
                out.push(m);
            }
        })
        .await?;
        Ok(out)
    }

    async fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        let cmd = format!(
            "UID FETCH {}:{} (UID FLAGS X-GM-LABELS) (CHANGEDSINCE {since_modseq})",
            uids.start(),
            uids.end()
        );
        let mut out = Vec::new();
        self.command("UID FETCH CHANGEDSINCE", &cmd, |r| {
            if let Response::Fetch(_, attrs) = r
                && let Some(u) = parse::flag_update(attrs)
                && uids.contains(&u.uid)
            {
                out.push(u);
            }
        })
        .await?;
        Ok(out)
    }

    async fn search_all_uids(&mut self) -> Result<Vec<u32>> {
        self.uid_search("UID SEARCH", "UID SEARCH ALL").await
    }

    async fn search_raw(&mut self, gmail_query: &str) -> Result<Vec<u32>> {
        let key = gm_raw(gmail_query)?;
        self.uid_search("UID SEARCH X-GM-RAW", &format!("UID SEARCH {key}"))
            .await
    }

    async fn search_raw_in(
        &mut self,
        uids: RangeInclusive<u32>,
        gmail_query: &str,
    ) -> Result<Vec<u32>> {
        let key = gm_raw(gmail_query)?;
        let (lo, hi) = uids.into_inner();
        self.uid_search(
            "UID SEARCH X-GM-RAW",
            &format!("UID SEARCH UID {lo}:{hi} {key}"),
        )
        .await
    }

    async fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        let mut raw = None;
        self.command(
            "UID FETCH BODY",
            &format!("UID FETCH {uid} (UID BODY.PEEK[])"),
            |r| {
                if let Response::Fetch(_, attrs) = r
                    && attrs
                        .iter()
                        .any(|a| matches!(a, AttributeValue::Uid(u) if *u == uid))
                {
                    for a in attrs {
                        if let AttributeValue::BodySection { data: Some(d), .. } = a {
                            raw = Some(d.to_vec());
                        }
                    }
                }
            },
        )
        .await?;
        raw.ok_or(CoreError::NotFound)
    }

    async fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<Vec<u32>> {
        let args = labels
            .iter()
            .map(|l| label_arg(l))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        let op = if add { "+X-GM-LABELS" } else { "-X-GM-LABELS" };
        self.uid_store(uids, op, &args).await
    }

    async fn store_flags(&mut self, uids: &[u32], add: bool, flags: Flags) -> Result<Vec<u32>> {
        let op = if add { "+FLAGS" } else { "-FLAGS" };
        self.uid_store(uids, op, &flag_names(flags).join(" ")).await
    }

    async fn move_uids(&mut self, uids: &[u32], to: SpecialUse) -> Result<Vec<(u32, u32)>> {
        self.move_impl(uids, to).await
    }

    async fn expunge_uids(&mut self, uids: &[u32]) -> Result<()> {
        if uids.is_empty() {
            return Ok(());
        }
        self.uid_store(uids, "+FLAGS", "\\Deleted").await?;
        self.command(
            "UID EXPUNGE",
            &format!("UID EXPUNGE {}", uid_set(uids)),
            |_| {},
        )
        .await
    }

    async fn search_msgid(&mut self, gm_msgid: u64) -> Result<Option<u32>> {
        let found = self
            .uid_search(
                "UID SEARCH X-GM-MSGID",
                &format!("UID SEARCH X-GM-MSGID {gm_msgid}"),
            )
            .await?;
        Ok(found.first().copied())
    }

    async fn search_thrid(&mut self, gm_thrid: u64) -> Result<Vec<u32>> {
        self.uid_search(
            "UID SEARCH X-GM-THRID",
            &format!("UID SEARCH X-GM-THRID {gm_thrid}"),
        )
        .await
    }

    async fn search_message_id(&mut self, id: &str) -> Result<Vec<u32>> {
        super::check_message_id(id)?;
        self.uid_search(
            "UID SEARCH HEADER",
            &format!("UID SEARCH HEADER Message-ID \"<{id}>\""),
        )
        .await
    }

    async fn append_draft(&mut self, raw: &[u8]) -> Result<()> {
        let path = self
            .folders
            .get(&SpecialUse::Drafts)
            .ok_or_else(|| CoreError::Imap("no \\Drafts folder".into()))?
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let head = format!("APPEND \"{path}\" (\\Draft \\Seen)");
        let conn = self.conn()?;
        conn.get_mut().set_limit(Some(APPEND_SILENCE_LIMIT));
        let done = append(conn, &head, raw).await;
        conn.get_mut().set_limit(Some(SILENCE_LIMIT));
        if !matches!(
            done,
            Ok(()) | Err(CoreError::Rejected(_) | CoreError::Throttled)
        ) {
            // The server may still wait for the literal: the next command
            // would be read as mail content.
            self.session = None;
        }
        done
    }
}

/// Sends `head`, waits for the go-ahead and sends `raw` as the literal.
/// `async-imap`'s own `append` gives up on any untagged response before the
/// go-ahead and drops the reason of a refusal.
async fn append<T>(conn: &mut async_imap::Session<T>, head: &str, raw: &[u8]) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let id = conn
        .run_command(format!("{head} {{{}}}", raw.len()))
        .await
        .map_err(imap_err)?;
    let mut sent = false;
    loop {
        let resp = conn
            .read_response()
            .await?
            .ok_or_else(|| CoreError::Imap("connection closed".into()))?;
        match resp.parsed() {
            Response::Continue { .. } if !sent => {
                sent = true;
                let stream = conn.get_mut();
                stream.write_all(raw).await?;
                stream.write_all(b"\r\n").await?;
                stream.flush().await?;
            }
            Response::Done {
                tag,
                status,
                outcome,
            } if *tag == id => {
                if sent && matches!(status, Status::Ok) {
                    return Ok(());
                }
                let info = outcome.information.as_deref().unwrap_or("");
                return Err(no_or_bad("APPEND", matches!(status, Status::No), info));
            }
            _ => {}
        }
    }
}

impl GmailSession {
    /// Appends a raw RFC 5322 message to the Inbox. Used by the live tests to
    /// put their own test mail in the account; nothing is sent to anyone.
    pub async fn append_to_inbox(&mut self, raw: &[u8]) -> Result<()> {
        self.conn()?
            .append("INBOX", None, None, raw)
            .await
            .map_err(imap_err)
    }

    async fn move_impl(&mut self, uids: &[u32], to: SpecialUse) -> Result<Vec<(u32, u32)>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let path = self
            .folders
            .get(&to)
            .ok_or_else(|| CoreError::Imap(format!("no {} folder", to.attr())))?
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let cmd = format!("UID MOVE {} \"{path}\"", uid_set(uids));
        let mut pairs = Vec::new();
        self.command("UID MOVE", &cmd, |r| {
            let code = match r {
                Response::Data { outcome, .. } | Response::Done { outcome, .. } => {
                    outcome.code.as_ref()
                }
                _ => None,
            };
            if let Some(ResponseCode::CopyUid(_, from, to)) = code {
                let (from, to) = (expand(from), expand(to));
                if from.len() == to.len() {
                    pairs.extend(from.into_iter().zip(to));
                }
            }
        })
        .await?;
        Ok(pairs)
    }
}

impl Idle for GmailSession {
    async fn idle_wait(&mut self, max: Duration) -> Result<IdleOutcome> {
        let mut session = self
            .session
            .take()
            .ok_or_else(|| CoreError::Imap("connection lost".into()))?;
        // Silence is normal here; `max` ends it.
        session.get_mut().set_limit(None);
        let mut handle = session.idle();
        timed(SILENCE_LIMIT, handle.init())
            .await?
            .map_err(imap_err)?;
        let deadline = tokio::time::Instant::now() + max;
        let outcome = loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break IdleOutcome::Timeout;
            }
            let (wait, _stop) = handle.wait_with_timeout(left);
            match wait.await.map_err(imap_err)? {
                IdleResponse::NewData(data) => {
                    // "* OK Still here" keep-alives are not changes.
                    if !matches!(
                        data.parsed(),
                        Response::Data {
                            status: Status::Ok,
                            ..
                        }
                    ) {
                        break IdleOutcome::Changed;
                    }
                }
                IdleResponse::Timeout | IdleResponse::ManualInterrupt => {
                    break IdleOutcome::Timeout;
                }
            }
        };
        let done = timed(SILENCE_LIMIT, handle.done()).await?;
        let mut session = done.map_err(imap_err)?;
        session.get_mut().set_limit(Some(SILENCE_LIMIT));
        self.session = Some(session);
        Ok(outcome)
    }
}

fn keep_alive(tcp: &TcpStream) -> std::io::Result<()> {
    SockRef::from(tcp).set_tcp_keepalive(
        &TcpKeepalive::new()
            .with_time(KEEPALIVE_AFTER)
            .with_interval(KEEPALIVE_EVERY),
    )
}

fn imap_err(e: async_imap::error::Error) -> CoreError {
    match e {
        async_imap::error::Error::Io(io) => CoreError::Io(io),
        other => CoreError::Imap(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// Signs in with an app password at a server that ends with `reply`
    /// (after the tag). Returns the result and the lines the client sent.
    async fn sign_in_at(reply: &'static str) -> (Result<()>, Vec<String>) {
        let (ours, theirs) = tokio::io::duplex(4096);
        let server = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(theirs);
            let mut lines = BufReader::new(r).lines();
            let command = lines.next_line().await.unwrap().unwrap();
            w.write_all(b"+ \r\n").await.unwrap();
            let answer = lines.next_line().await.unwrap().unwrap();
            let tag = command.split(' ').next().unwrap().to_owned();
            w.write_all(format!("{tag} {reply}\r\n").as_bytes())
                .await
                .unwrap();
            vec![command, answer]
        });
        let password = Credential::Password("abcdabcdabcdabcd".into());
        let client = async_imap::Client::new(ours);
        let r = authenticate(client, "u@example.com", &password).await;
        (r.map(drop), server.await.unwrap())
    }

    #[tokio::test]
    async fn an_app_password_goes_out_as_sasl_plain() {
        let (r, sent) = sign_in_at("OK u@example.com authenticated (Success)").await;
        r.unwrap();
        assert!(sent[0].ends_with(" AUTHENTICATE PLAIN"), "{}", sent[0]);
        let payload = base64::prelude::BASE64_STANDARD.decode(&sent[1]).unwrap();
        assert_eq!(payload, b"\0u@example.com\0abcdabcdabcdabcd");
    }

    #[tokio::test]
    async fn only_a_refused_password_asks_for_a_new_one() {
        for no in [
            "NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)",
            "NO [ALERT] Invalid credentials (Failure)",
            "NO [ALERT] Application-specific password required: https://support.google.com/accounts/answer/185833 (Failure)",
        ] {
            let (r, _) = sign_in_at(no).await;
            let e = r.unwrap_err();
            assert!(
                matches!(e, CoreError::Auth(AuthError::PasswordRejected)),
                "{no}: {e}"
            );
        }
        for no in [
            "NO [ALERT] Too many simultaneous connections. (Failure)",
            "NO [UNAVAILABLE] Temporary System Error (Failure)",
            "BAD Could not parse command",
        ] {
            let (r, _) = sign_in_at(no).await;
            let e = r.unwrap_err();
            assert!(matches!(e, CoreError::Imap(_)), "{no}: {e}");
            assert!(!e.to_string().contains("abcdabcd"));
        }
    }

    #[tokio::test]
    async fn a_silent_connection_is_probed() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        assert!(!SockRef::from(&tcp).keepalive().unwrap());
        keep_alive(&tcp).unwrap();
        let sock = SockRef::from(&tcp);
        assert!(sock.keepalive().unwrap());
        assert_eq!(sock.tcp_keepalive_time().unwrap(), KEEPALIVE_AFTER);
        assert_eq!(sock.tcp_keepalive_interval().unwrap(), KEEPALIVE_EVERY);
    }

    #[test]
    fn raw_query_is_quoted() {
        assert_eq!(
            gm_raw("category:primary").unwrap(),
            "X-GM-RAW \"category:primary\""
        );
        assert_eq!(gm_raw(r#"a"b\c"#).unwrap(), r#"X-GM-RAW "a\"b\\c""#);
        assert!(gm_raw("a\r\nb").is_err());
    }

    #[test]
    fn no_text_classification() {
        for info in [
            "[UNAVAILABLE] Temporary",
            "[LIMIT] too many",
            "[INUSE] busy",
            "[SERVERBUG] x",
            "[OVERQUOTA] x",
            "[THROTTLED] slow down",
            "System Error",
        ] {
            assert!(
                matches!(no_or_bad("UID STORE", true, info), CoreError::Throttled),
                "{info}"
            );
        }
        assert!(matches!(
            no_or_bad("UID STORE", true, "no such"),
            CoreError::Rejected(_)
        ));
        // A code counts only as a bracketed response code, not in prose.
        assert!(matches!(
            no_or_bad("UID STORE", true, "Label name over the length limit"),
            CoreError::Rejected(_)
        ));
        assert!(matches!(
            no_or_bad("UID MOVE", true, ""),
            CoreError::Rejected(_)
        ));
        assert!(matches!(
            no_or_bad("UID EXPUNGE", true, ""),
            CoreError::Rejected(_)
        ));
        assert!(matches!(
            no_or_bad("UID FETCH BODY", true, "some messages could not be fetched"),
            CoreError::Rejected(_)
        ));
        assert!(matches!(
            no_or_bad("UID SEARCH X-GM-MSGID", true, ""),
            CoreError::Imap(_)
        ));
        assert!(matches!(
            no_or_bad("UID STORE", false, ""),
            CoreError::Imap(_)
        ));
    }
}
