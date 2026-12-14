//! Sending mail over SMTP.

use std::future::Future;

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

pub trait SmtpSender: Send + Sync {
    /// Hands `raw` to the server for every address in `rcpt`.
    fn send(
        &self,
        envelope_from: &str,
        rcpt: &[String],
        raw: &[u8],
    ) -> impl Future<Output = Result<(), SmtpError>> + Send;
}
