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
    /// The user's organisation does not let them use the app; the number is that
    /// of Microsoft (`AADSTS…`).
    #[error("the organisation has not approved this app (AADSTS{0})")]
    NeedsAdmin(u32),
    /// The user typed something that is no app password; it was not sent.
    #[error("not an app password")]
    NotAnAppPassword,
    #[error("not an email address")]
    NotAnAddress,
    /// Google does not accept the app password (wrong, or revoked).
    #[error("app password rejected")]
    PasswordRejected,
    /// The mail on this Mac belongs to another account, named here.
    #[error("this Mac holds the mail of {0}")]
    OtherAccount(String),
    /// The mail of this address is here, but from another provider.
    #[error("the mail of {0} is here from another provider")]
    OtherProvider(String),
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
    #[error(transparent)]
    Smime(#[from] crate::smime::SmimeError),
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
    /// The translation service of macOS failed. A missing language pack and
    /// a cancel are not errors; see [`crate::translate::Stopped`].
    #[error("the translation service failed")]
    Translate,
    /// No summary from the language model of macOS. It refuses some mails, so
    /// this is no fault of the app.
    #[error("no summary for this mail")]
    Summarize,
}

impl CoreError {
    /// What a log may say about this error: its kind and a numeric code.
    /// The text of an error can hold an address, a subject, a file name or
    /// a URL, so it never goes to a log.
    pub fn class(&self) -> String {
        match self {
            Self::Db(e) => match e.sqlite_error() {
                Some(f) => format!("db {}", f.extended_code),
                None => "db".into(),
            },
            Self::Io(e) => io_class(e),
            Self::Imap(_) => "imap".into(),
            Self::Auth(AuthError::InvalidGrant) => "auth invalid_grant".into(),
            Self::Auth(AuthError::Network(_)) => "auth network".into(),
            Self::Auth(AuthError::Keychain(_)) => "auth keychain".into(),
            Self::Auth(AuthError::Denied(_)) => "auth denied".into(),
            Self::Auth(AuthError::NeedsAdmin(code)) => format!("auth needs_admin {code}"),
            Self::Auth(AuthError::NotAnAppPassword) => "auth not_an_app_password".into(),
            Self::Auth(AuthError::NotAnAddress) => "auth not_an_address".into(),
            Self::Auth(AuthError::PasswordRejected) => "auth password_rejected".into(),
            Self::Auth(AuthError::OtherAccount(_)) => "auth other_account".into(),
            Self::Auth(AuthError::OtherProvider(_)) => "auth other_provider".into(),
            Self::Parse(_) => "parse".into(),
            Self::Compose(_) => "compose".into(),
            Self::Smime(e) => format!("smime {}", e.code()),
            Self::Throttled => "throttled".into(),
            Self::Rejected(_) => "rejected".into(),
            Self::NotFound => "not_found".into(),
            Self::Refused(_) => "refused".into(),
            Self::SyncBusy => "sync_busy".into(),
            Self::Translate => "translate".into(),
            Self::Summarize => "summarize".into(),
        }
    }
}

/// [`CoreError::class`] for an I/O error on its own.
pub fn io_class(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(code) => format!("io {:?} {code}", e.kind()),
        None => format!("io {:?}", e.kind()),
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn a_class_has_the_code_but_not_the_text() {
        let class = |e: CoreError| e.class();
        let secret = || "anna@example.com".to_string();
        assert_eq!(class(CoreError::Imap(secret())), "imap");
        assert_eq!(class(CoreError::Rejected(secret())), "rejected");
        assert_eq!(class(AuthError::Network(secret()).into()), "auth network");
        assert_eq!(class(AuthError::Keychain(secret()).into()), "auth keychain");
        assert_eq!(
            class(AuthError::OtherAccount(secret()).into()),
            "auth other_account"
        );
        let e = io::Error::new(io::ErrorKind::TimedOut, secret());
        assert_eq!(class(e.into()), "io TimedOut");
        let refused = if cfg!(target_os = "macos") { 61 } else { 111 };
        let e = io::Error::from_raw_os_error(refused);
        assert_eq!(class(e.into()), format!("io ConnectionRefused {refused}"));
        let e = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(5), Some(secret()));
        assert_eq!(class(e.into()), "db 5");
        assert_eq!(class(rusqlite::Error::InvalidQuery.into()), "db");
    }
}
