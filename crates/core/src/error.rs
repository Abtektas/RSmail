//! Error types shared by every part of the core.

use thiserror::Error;

/// Failures of the OAuth / credential layer.
#[derive(Debug, Error)]
pub enum AuthError {
    /// The refresh token was revoked or expired; the user must sign in again.
    #[error("refresh token rejected (invalid_grant)")]
    InvalidGrant,
    #[error("network error during auth: {0}")]
    Network(String),
    #[error("keychain error: {0}")]
    Keychain(String),
    /// The user cancelled or did not finish the browser sign-in.
    #[error("sign-in not completed: {0}")]
    Denied(String),
}

/// Top-level error of the core crate.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("imap error: {0}")]
    Imap(String),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error("parse error: {0}")]
    Parse(String),
    /// The draft cannot be sent as it is.
    #[error("{0}")]
    Compose(#[from] crate::compose::mime::ComposeError),
    /// The server asked us to slow down (bandwidth or rate limit).
    #[error("throttled by server")]
    Throttled,
    /// The server answered a command with a tagged `NO`: it will not do it.
    #[error("rejected by server: {0}")]
    Rejected(String),
    #[error("not found")]
    NotFound,
    /// A request the reader will not make: a private address, a non-image,
    /// remote content in spam.
    #[error("refused: {0}")]
    Refused(String),
    /// Another process is syncing this data dir.
    #[error("another process is syncing this mailbox")]
    SyncBusy,
}

pub type Result<T> = std::result::Result<T, CoreError>;
