//! Keeps the local store in step with Gmail.

pub mod bodies;
pub mod drafts;
pub mod incremental;
pub mod initial;
pub mod scheduler;
pub mod senders;

use crate::{AuthError, CoreError, Result};

/// Runs `op`; if it fails in a way a new connection can fix (dropped
/// connection, expired access token), calls `reconnect` once and runs `op`
/// again. A revoked sign-in (`InvalidGrant`, `PasswordRejected`) is not retried.
pub async fn with_reconnect<I, T>(
    imap: &mut I,
    mut reconnect: impl AsyncFnMut(&mut I) -> Result<()>,
    mut op: impl AsyncFnMut(&mut I) -> Result<T>,
) -> Result<T> {
    match op(imap).await {
        Err(e) if is_reconnectable(&e) => {
            reconnect(imap).await?;
            op(imap).await
        }
        other => other,
    }
}

fn is_reconnectable(e: &CoreError) -> bool {
    matches!(
        e,
        CoreError::Io(_) | CoreError::Imap(_) | CoreError::Auth(AuthError::Network(_))
    )
}

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
