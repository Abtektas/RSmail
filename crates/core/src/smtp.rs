//! Sending mail over SMTP.

use crate::auth::{Credential, Login};
use lettre::address::{Address, Envelope};
use lettre::transport::smtp::AsyncSmtpTransport;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{AsyncTransport, Tokio1Executor};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

const SMTP_HOST: &str = "smtp.gmail.com";
/// To connect. After that lettre waits without a limit: see [`within`].
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// The whole conversation, without the time for the message itself.
const TALK_TIMEOUT: Duration = Duration::from_secs(120);
/// The slowest upload that is waited for, in bytes a second.
const SLOWEST: u64 = 16 * 1024;

/// How a send attempt failed. The outbox decides from this whether to
/// retry, and whether Gmail must be checked first.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SmtpError {
    /// The server refused the message for good (5xx).
    #[error("{0}")]
    Permanent(String),
    /// Nothing was handed over; trying again later is safe (4xx, connect,
    /// TLS or auth trouble before `DATA`).
    #[error("{0}")]
    Transient(String),
    /// The connection broke after `DATA` was sent: the message may have
    /// gone out. Check Gmail before sending again.
    #[error("{0}")]
    AfterData(String),
}

impl SmtpError {
    /// What a log may say about this error: the server's text can hold an
    /// address.
    pub fn class(&self) -> &'static str {
        match self {
            Self::Permanent(_) => "permanent",
            Self::Transient(_) => "transient",
            Self::AfterData(_) => "after_data",
        }
    }
}

pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<(), SmtpError>> + Send + 'a>>;

/// Object safe, so the service and the scheduler hold an
/// `Arc<dyn SmtpSender>` without another type parameter.
pub trait SmtpSender: Send + Sync {
    /// Hands `raw` to the server for every address in `rcpt`.
    fn send<'a>(
        &'a self,
        envelope_from: &'a str,
        rcpt: &'a [String],
        raw: &'a [u8],
    ) -> SendFuture<'a>;
}

/// Used until a real sender is set: every send waits for a retry.
pub struct NoSmtp;

impl SmtpSender for NoSmtp {
    fn send<'a>(&'a self, _: &'a str, _: &'a [String], _: &'a [u8]) -> SendFuture<'a> {
        Box::pin(async { Err(SmtpError::Transient("sending is not set up".into())) })
    }
}

/// Gmail's submission server, `smtp.gmail.com:465` with implicit TLS.
pub struct GmailSmtp {
    login: Arc<Login>,
    email: String,
}

impl GmailSmtp {
    pub fn new(login: Arc<Login>, email: impl Into<String>) -> Self {
        Self {
            login,
            email: email.into(),
        }
    }
}

impl SmtpSender for GmailSmtp {
    fn send<'a>(
        &'a self,
        envelope_from: &'a str,
        rcpt: &'a [String],
        raw: &'a [u8],
    ) -> SendFuture<'a> {
        Box::pin(self.send_now(envelope_from, rcpt, raw))
    }
}

impl GmailSmtp {
    async fn send_now(
        &self,
        envelope_from: &str,
        rcpt: &[String],
        raw: &[u8],
    ) -> Result<(), SmtpError> {
        let addr = |s: &str| {
            s.parse::<Address>()
                .map_err(|e| SmtpError::Permanent(format!("bad address {s}: {e}")))
        };
        let to = rcpt
            .iter()
            .map(|r| addr(r))
            .collect::<Result<Vec<_>, _>>()?;
        let envelope = Envelope::new(Some(addr(envelope_from)?), to)
            .map_err(|e| SmtpError::Permanent(e.to_string()))?;
        let credential = self
            .login
            .credential()
            .await
            .map_err(|e| SmtpError::Transient(format!("sign-in: {e}")))?;
        let (mechanism, secret) = match credential {
            Credential::AccessToken(t) => (Mechanism::Xoauth2, t),
            Credential::Password(p) => (Mechanism::Plain, p),
        };
        let transport = AsyncSmtpTransport::<Tokio1Executor>::relay(SMTP_HOST)
            .map_err(|e| SmtpError::Transient(e.to_string()))?
            .credentials(Credentials::new(self.email.clone(), secret))
            .authentication(vec![mechanism])
            .timeout(Some(CONNECT_TIMEOUT))
            .build();
        let limit = TALK_TIMEOUT + Duration::from_secs(raw.len() as u64 / SLOWEST);
        within(limit, transport.send_raw(&envelope, raw))
            .await?
            .map(drop)
            .map_err(|e| {
                let code = e.status().and_then(|c| c.to_string().parse::<u16>().ok());
                tracing::warn!(code, tls = e.is_tls(), "SMTP error");
                classify(code, e.is_tls(), e.to_string())
            })
    }
}

/// Ends a conversation that went silent: it would hold up the sync for good.
/// The message may have gone out by then.
async fn within<T>(limit: Duration, talk: impl Future<Output = T>) -> Result<T, SmtpError> {
    tokio::time::timeout(limit, talk).await.map_err(|_| {
        tracing::warn!("SMTP timed out");
        SmtpError::AfterData(format!("no answer from {SMTP_HOST}"))
    })
}

/// Maps an SMTP failure: `code` is the server's reply code, if it sent one.
fn classify(code: Option<u16>, tls: bool, msg: String) -> SmtpError {
    match code {
        // Auth refused: retry with a fresh token rather than drop the mail.
        Some(530 | 534 | 535) => SmtpError::Transient(msg),
        Some(500..=599) => SmtpError::Permanent(msg),
        Some(_) => SmtpError::Transient(msg),
        None if tls => SmtpError::Transient(msg),
        None => SmtpError::AfterData(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exactly one rustls crypto provider must be compiled in: with two,
    /// building a TLS config that takes the default one panics at runtime.
    #[test]
    #[expect(
        deprecated,
        reason = "it panics with two providers, which is what is tested"
    )]
    fn tls_configs_build() {
        assert!(AsyncSmtpTransport::<Tokio1Executor>::relay(SMTP_HOST).is_ok());
        let _ = tokio_rustls::rustls::ClientConfig::builder();
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_server_ends_the_send() {
        let silent = std::future::pending::<()>();
        let e = within(TALK_TIMEOUT, silent).await.unwrap_err();
        assert!(matches!(e, SmtpError::AfterData(_)), "{e:?}");
        assert_eq!(within(TALK_TIMEOUT, async { 1 }).await, Ok(1));
    }

    #[test]
    fn classify_lettre_errors() {
        let c = |code, tls| classify(code, tls, "m".into());
        assert_eq!(c(Some(550), false), SmtpError::Permanent("m".into()));
        assert_eq!(c(Some(552), false), SmtpError::Permanent("m".into()));
        assert_eq!(c(Some(421), false), SmtpError::Transient("m".into()));
        assert_eq!(c(Some(451), false), SmtpError::Transient("m".into()));
        // Auth refused: the token may be stale; a later attempt gets a
        // fresh one, so this is not the message's fault.
        assert_eq!(c(Some(535), false), SmtpError::Transient("m".into()));
        assert_eq!(c(Some(534), false), SmtpError::Transient("m".into()));
        // TLS handshake: nothing was sent.
        assert_eq!(c(None, true), SmtpError::Transient("m".into()));
        // I/O or timeout: lettre cannot say whether DATA was sent.
        assert_eq!(c(None, false), SmtpError::AfterData("m".into()));
    }
}
