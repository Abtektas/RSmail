//! Keeps the local store in step with Gmail.

pub mod incremental;
pub mod initial;

use crate::{AuthError, CoreError, Result};

/// Runs `op`; if it fails in a way a new connection can fix (dropped
/// connection, expired access token), calls `reconnect` once and runs `op`
/// again. A revoked sign-in (`InvalidGrant`) is not retried.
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
