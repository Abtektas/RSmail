//! Signing in: OAuth for an installed app at Google or Microsoft, or an app
//! password, where the secrets are stored, and the SASL payloads used by IMAP and SMTP.

mod login;
mod oauth;
mod secrets;

pub use login::{AppPassword, Credential, Login};
pub use oauth::{
    AccessToken, MICROSOFT_SCOPE, OAuthClient, Provider, RefreshToken, Refreshed, SCOPE, Tokens,
    pkce_challenge, pkce_pair,
};
pub use secrets::{KeychainStore, MemoryStore, SecretStore};

use crate::{AuthError, Result};
use reqwest::Url;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

/// A cached access token is refreshed when less than this is left.
const REFRESH_MARGIN: Duration = Duration::from_secs(120);

/// The SASL XOAUTH2 initial response (before base64).
pub fn xoauth2_payload(email: &str, token: &str) -> String {
    format!("user={email}\x01auth=Bearer {token}\x01\x01")
}

/// Hands out valid access tokens for one account. The refresh token lives
/// in the [`SecretStore`]; the access token only in memory.
pub struct TokenManager {
    client: OAuthClient,
    secrets: Arc<dyn SecretStore>,
    email: String,
    cached: Mutex<Option<AccessToken>>,
}

impl TokenManager {
    pub fn new(
        client: OAuthClient,
        secrets: Arc<dyn SecretStore>,
        email: impl Into<String>,
    ) -> Self {
        TokenManager {
            client,
            secrets,
            email: email.into(),
            cached: Mutex::new(None),
        }
    }

    pub fn email(&self) -> &str {
        &self.email
    }

    /// Runs the browser sign-in and stores the refresh token under the
    /// account the provider reports, so a token is never filed under the wrong
    /// address. Nothing is stored for an address that `accept` refuses.
    pub async fn sign_in(
        client: OAuthClient,
        secrets: Arc<dyn SecretStore>,
        open_browser: impl Fn(&Url),
        accept: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Self> {
        let tokens = client.authorize(open_browser).await?;
        accept(&tokens.email)?;
        let tm = TokenManager::new(client, secrets, tokens.email);
        tm.secrets.set(&tm.secret_key(), &tokens.refresh_token)?;
        *tm.cached.lock().await = Some(tokens.access);
        Ok(tm)
    }

    /// A valid access token. Without a stored refresh token this is
    /// `AuthError::InvalidGrant`: the user has to sign in.
    pub async fn access_token(&self) -> Result<String> {
        let mut cached = self.cached.lock().await;
        if let Some(t) = cached.as_ref()
            && t.remaining() > REFRESH_MARGIN
        {
            return Ok(t.token.clone());
        }
        let refresh = self
            .secrets
            .get(&self.secret_key())?
            .ok_or(AuthError::InvalidGrant)?;
        let fresh = self.client.refresh(&refresh).await?;
        if let Some(new) = &fresh.refresh_token
            && let Err(e) = self.secrets.set(&self.secret_key(), &new.0)
        {
            // The old one works until its own end, and the next refresh gives
            // another new one.
            tracing::warn!(class = e.class(), "new refresh token not stored");
        }
        let token = fresh.access.token.clone();
        *cached = Some(fresh.access);
        Ok(token)
    }

    /// Forgets `token`, which the server did not take, so that the next call
    /// gets a new one.
    pub(crate) async fn drop_access_token(&self, token: &str) {
        let mut cached = self.cached.lock().await;
        if cached.as_ref().is_some_and(|t| t.token == token) {
            *cached = None;
        }
    }

    fn secret_key(&self) -> String {
        token_key(self.client.provider(), &self.email)
    }
}

/// One address can have an account at both, so each has a name of its own.
fn token_key(provider: Provider, email: &str) -> String {
    match provider {
        Provider::Google => format!("refresh_token:{email}"),
        Provider::Microsoft => format!("microsoft_refresh_token:{email}"),
    }
}

/// Deletes what `email` signs in with, every way.
pub fn forget(secrets: &dyn SecretStore, email: &str) -> Result<()> {
    secrets.delete(&login::password_key(email))?;
    secrets.delete(&token_key(Provider::Google, email))?;
    secrets.delete(&token_key(Provider::Microsoft, email))
}
