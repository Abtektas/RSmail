//! The two ways an account signs in to Gmail's IMAP and SMTP servers: with
//! Google (OAuth) or with an app password.

use super::{SecretStore, TokenManager, xoauth2_payload};
use crate::{AuthError, Result};
use std::sync::Arc;

/// An app password from <https://myaccount.google.com/apppasswords>.
pub struct AppPassword(String);

impl AppPassword {
    /// Google shows 16 lowercase letters in four groups; the spaces are not
    /// part of it. Anything else is refused here: it may be the password of
    /// the Google account, which must not be sent or stored.
    pub fn parse(typed: &str) -> Result<Self> {
        let p: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
        if p.len() == 16 && p.bytes().all(|b| b.is_ascii_lowercase()) {
            Ok(Self(p))
        } else {
            Err(AuthError::NotAnAppPassword.into())
        }
    }

    pub fn credential(&self) -> Credential {
        Credential::Password(self.0.clone())
    }

    pub fn store(&self, secrets: &dyn SecretStore, email: &str) -> Result<()> {
        secrets.set(&password_key(email), &self.0)
    }
}

/// What the server is shown for one connection.
pub enum Credential {
    AccessToken(String),
    Password(String),
}

impl Credential {
    /// The SASL mechanism.
    pub fn mechanism(&self) -> &'static str {
        match self {
            Self::AccessToken(_) => "XOAUTH2",
            Self::Password(_) => "PLAIN",
        }
    }

    /// The SASL initial response (before base64).
    pub fn payload(&self, email: &str) -> String {
        match self {
            Self::AccessToken(token) => xoauth2_payload(email, token),
            Self::Password(password) => format!("\0{email}\0{password}"),
        }
    }
}

/// How one account signs in. The secret itself stays in the [`SecretStore`].
pub enum Login {
    Google(Box<TokenManager>),
    AppPassword {
        secrets: Arc<dyn SecretStore>,
        email: String,
    },
}

impl From<TokenManager> for Login {
    fn from(tm: TokenManager) -> Self {
        Self::Google(Box::new(tm))
    }
}

impl Login {
    /// What to sign in with now. Without a stored secret this is
    /// `AuthError::InvalidGrant`: the user has to sign in.
    pub async fn credential(&self) -> Result<Credential> {
        match self {
            Self::Google(tm) => tm.access_token().await.map(Credential::AccessToken),
            Self::AppPassword { secrets, email } => secrets
                .get(&password_key(email))?
                .map(Credential::Password)
                .ok_or_else(|| AuthError::InvalidGrant.into()),
        }
    }
}

pub(super) fn password_key(email: &str) -> String {
    format!("app_password:{email}")
}
