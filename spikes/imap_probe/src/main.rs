//! Throwaway F0 spike: answers S1, S2, S3, S4, S8 against the real account.
//! Safety: every mutating command targets only messages found by the probe's
//! own Message-ID (`<probe-...@imap-probe.local>`), never an arbitrary UID.

use anyhow::{Context, Result, anyhow, bail};
use async_imap::imap_proto::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::StreamExt;
use rand::Rng;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::{ClientConfig, RootCertStore, pki_types::ServerName};

type Session = async_imap::Session<TlsStream<TcpStream>>;

const SCOPE: &str = "https://mail.google.com/";
const ALL_MAIL: &str = "[Gmail]/All Mail";
const TRASH: &str = "[Gmail]/Trash";

fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap()).join(".config/mailclient")
}

struct Client {
    id: String,
    secret: String,
    auth_uri: String,
    token_uri: String,
}

fn load_client() -> Result<Client> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config_dir().join("client_secret.json"))?)?;
    let i = &v["installed"];
    let s = |k: &str| i[k].as_str().map(str::to_owned).ok_or_else(|| anyhow!("missing {k}"));
    Ok(Client { id: s("client_id")?, secret: s("client_secret")?, auth_uri: s("auth_uri")?, token_uri: s("token_uri")? })
}

/// Loopback + PKCE (S256). Returns the refresh token.
async fn authorize(c: &Client) -> Result<String> {
    let verifier: String = rand::rng()
        .sample_iter(rand::distr::Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let url = reqwest::Url::parse_with_params(
        &c.auth_uri,
        &[
            ("client_id", c.id.as_str()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )?;
    eprintln!("Opening browser for Google sign-in...");
    std::process::Command::new("open").arg(url.as_str()).status()?;
    let (mut sock, _) = listener.accept().await?;
    let mut buf = vec![0u8; 8192];
    let n = sock.read(&mut buf).await?;
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req.split_whitespace().nth(1).context("bad redirect request")?;
    let cb = reqwest::Url::parse(&format!("http://x{path}"))?;
    let code = cb
        .query_pairs()
        .find(|(k, _)| k == "code")
        .map(|(_, v)| v.into_owned())
        .context("no code in redirect (consent denied?)")?;
    sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nimap_probe: signed in, you can close this tab.")
        .await?;
    let tok: serde_json::Value = reqwest::Client::new()
        .post(&c.token_uri)
        .form(&[
            ("code", code.as_str()),
            ("client_id", &c.id),
            ("client_secret", &c.secret),
            ("redirect_uri", &redirect),
            ("grant_type", "authorization_code"),
            ("code_verifier", &verifier),
        ])
        .send()
        .await?
        .json()
        .await?;
    tok["refresh_token"].as_str().map(str::to_owned).ok_or_else(|| anyhow!("no refresh_token: {}", tok["error"]))
}

async fn access_token(c: &Client) -> Result<String> {
    let path = config_dir().join("probe_token");
    let refresh = match std::fs::read_to_string(&path) {
        Ok(t) => t.trim().to_owned(),
        Err(_) => {
            let t = authorize(c).await?;
            std::fs::write(&path, &t)?;
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
            t
        }
    };
    let tok: serde_json::Value = reqwest::Client::new()
        .post(&c.token_uri)
        .form(&[
            ("client_id", c.id.as_str()),
            ("client_secret", &c.secret),
            ("refresh_token", &refresh),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await?
        .json()
        .await?;
    tok["access_token"].as_str().map(str::to_owned).ok_or_else(|| anyhow!("refresh failed: {}", tok["error"]))
}

struct XOAuth2(String);
impl async_imap::Authenticator for &XOAuth2 {
    type Response = String;
    fn process(&mut self, _challenge: &[u8]) -> String {
        self.0.clone()
    }
}

async fn connect(email: &str, token: &str) -> Result<Session> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let tcp = TcpStream::connect(("imap.gmail.com", 993)).await?;
    let tls = TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("imap.gmail.com")?, tcp)
        .await?;
    let mut client = async_imap::Client::new(tls);
    client.read_response().await?.context("no greeting")?;
    let auth = XOAuth2(format!("user={email}\x01auth=Bearer {token}\x01\x01"));
    client.authenticate("XOAUTH2", &auth).await.map_err(|(e, _)| anyhow!("auth failed: {e}"))
}

/// Sends a raw command and prints every response until the tagged completion.
async fn raw(s: &mut Session, cmd: &str) -> Result<Vec<String>> {
    println!(">> {cmd}");
    s.run_command(cmd).await?;
    let mut lines = Vec::new();
    while let Some(r) = s.read_response().await? {
        let line = format!("{:?}", r.parsed());
        println!("<< {line}");
        let done = matches!(r.parsed(), Response::Done { .. });
        lines.push(line);
        if done {
            break;
        }
    }
    Ok(lines)
}

async fn probe_uid(s: &mut Session, msgid: &str) -> Result<Option<u32>> {
    let uids = s.uid_search(format!("X-GM-RAW \"rfc822msgid:{msgid}\"")).await?;
    if uids.len() > 1 {
        bail!("probe Message-ID matched {} messages; refusing to continue", uids.len());
    }
    Ok(uids.into_iter().next())
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let email = std::env::var("PROBE_EMAIL").context("set PROBE_EMAIL")?;
    let c = load_client()?;
    let token = access_token(&c).await?;
    match args.first().map(String::as_str) {
        Some("caps") => {
            let mut s = connect(&email, &token).await?;
            raw(&mut s, "CAPABILITY").await?;
            raw(&mut s, "LIST \"\" \"*\"").await?;
            s.logout().await?;
        }
        Some("send") => {
            use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
            use lettre::transport::smtp::authentication::{Credentials, Mechanism};
            let msgid = format!("probe-{}@imap-probe.local", uuid::Uuid::new_v4());
            let m = Message::builder()
                .from(email.parse()?)
                .to(email.parse()?)
                .subject("imap-probe test message (safe to delete)")
                .message_id(Some(format!("<{msgid}>")))
                .body("F0 spike probe message.".to_owned())?;
            AsyncSmtpTransport::<Tokio1Executor>::relay("smtp.gmail.com")?
                .credentials(Credentials::new(email.clone(), token.clone()))
                .authentication(vec![Mechanism::Xoauth2])
                .build()
                .send(m)
                .await?;
            println!("sent, Message-ID <{msgid}>; waiting 8 s for Gmail to index");
            tokio::time::sleep(std::time::Duration::from_secs(8)).await;
            let mut s = connect(&email, &token).await?;
            s.select(ALL_MAIL).await?;
            match probe_uid(&mut s, &msgid).await? {
                Some(uid) => {
                    raw(&mut s, &format!("UID FETCH {uid} (X-GM-MSGID X-GM-THRID X-GM-LABELS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])")).await?;
                }
                None => println!("S4: NOT FOUND by rfc822msgid (Message-ID rewritten or not indexed yet)"),
            }
            println!("next: imap_probe modseq|thrid|expunge {msgid}");
            s.logout().await?;
        }
        Some(cmd @ ("modseq" | "thrid" | "expunge" | "trash")) => {
            let msgid = args.get(1).context("pass the probe Message-ID (without <>)")?;
            if !msgid.ends_with("@imap-probe.local") {
                bail!("refusing: not a probe Message-ID");
            }
            let mut s = connect(&email, &token).await?;
            let mb = s.select_condstore(ALL_MAIL).await?;
            let uid = probe_uid(&mut s, msgid).await?.context("probe message not found in All Mail")?;
            match cmd {
                "modseq" => {
                    let before = mb.highest_modseq.context("no HIGHESTMODSEQ (CONDSTORE missing?)")?;
                    println!("HIGHESTMODSEQ before: {before}");
                    raw(&mut s, &format!("UID STORE {uid} +X-GM-LABELS (imap-probe)")).await?;
                    let out = raw(&mut s, &format!("UID FETCH {uid} (UID X-GM-LABELS MODSEQ) (CHANGEDSINCE {before})")).await?;
                    let seen = out.iter().any(|l| l.contains("Fetch"));
                    println!("S2: label change {} MODSEQ", if seen { "BUMPS" } else { "does NOT bump" });
                    raw(&mut s, &format!("UID STORE {uid} -X-GM-LABELS (imap-probe)")).await?;
                }
                "thrid" => {
                    raw(&mut s, &format!("UID FETCH {uid} (UID X-GM-MSGID X-GM-THRID)")).await?;
                    let typed: Vec<_> = s.uid_fetch(uid.to_string(), "(UID X-GM-MSGID X-GM-THRID)").await?.collect().await;
                    for f in typed {
                        let f = f?;
                        println!("typed Fetch: uid={:?} msgid={:?} (no gmail_thr_id accessor in async-imap 0.12)", f.uid, f.gmail_msg_id());
                    }
                }
                "trash" => {
                    raw(&mut s, &format!("UID STORE {uid} -FLAGS (\\Deleted)")).await?;
                    raw(&mut s, &format!("UID MOVE {uid} \"{TRASH}\"")).await?;
                    println!("after MOVE, in All Mail: {}", probe_uid(&mut s, msgid).await?.is_some());
                    s.select(TRASH).await?;
                    println!("S3b: in Trash after UID MOVE: {}", probe_uid(&mut s, msgid).await?.is_some());
                }
                "expunge" => {
                    raw(&mut s, &format!("UID STORE {uid} +FLAGS (\\Deleted)")).await?;
                    raw(&mut s, &format!("UID EXPUNGE {uid}")).await?;
                    let still = probe_uid(&mut s, msgid).await?;
                    println!("after EXPUNGE, in All Mail: {}", still.is_some());
                    s.select(TRASH).await?;
                    let in_trash = probe_uid(&mut s, msgid).await?;
                    println!("S3: in Trash after EXPUNGE from All Mail: {}", in_trash.is_some());
                }
                _ => unreachable!(),
            }
            s.logout().await?;
        }
        _ => bail!("usage: imap_probe caps|send|modseq <msgid>|thrid <msgid>|expunge <msgid>"),
    }
    Ok(())
}
