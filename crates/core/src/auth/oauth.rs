//! OAuth 2.0 for installed apps: loopback redirect with PKCE (RFC 7636).

use crate::{AuthError, CoreError, Result};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Full IMAP/SMTP access, plus `openid email` so the token response
/// carries an ID token naming the account that consented.
pub const SCOPE: &str = "https://mail.google.com/ openid email";

/// How long `authorize` waits for the browser to come back.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// A PKCE verifier (64 chars, base64url of 48 random bytes) and its S256
/// challenge.
pub fn pkce_pair() -> (String, String) {
    let verifier = random_token(48);
    let challenge = pkce_challenge(&verifier);
    (verifier, challenge)
}

pub fn pkce_challenge(verifier: &str) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the OS random source is available");
    BASE64_URL_SAFE_NO_PAD.encode(buf)
}

#[derive(Clone)]
pub struct AccessToken {
    pub token: String,
    /// Wall-clock time, not `Instant`: on macOS `Instant` stops while the
    /// Mac sleeps, so a token would still look fresh after a night asleep.
    pub expires_at: SystemTime,
}

impl AccessToken {
    pub fn remaining(&self) -> Duration {
        self.expires_at
            .duration_since(SystemTime::now())
            .unwrap_or(Duration::ZERO)
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessToken")
            .field("token", &"<redacted>")
            .field("remaining", &self.remaining())
            .finish()
    }
}

/// Result of a sign-in.
pub struct Tokens {
    pub refresh_token: String,
    pub access: AccessToken,
    /// The Google account that consented, from the ID token.
    pub email: String,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("refresh_token", &"<redacted>")
            .field("access", &self.access)
            .field("email", &self.email)
            .finish()
    }
}

/// The OAuth client registered in Google Cloud ("Desktop app" type).
pub struct OAuthClient {
    client_id: String,
    client_secret: String,
    auth_uri: Url,
    token_uri: Url,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct ClientFile {
    installed: InstalledClient,
}

const AUTH_URI: &str = "https://accounts.google.com/o/oauth2/auth";
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

#[derive(Deserialize)]
struct InstalledClient {
    client_id: String,
    client_secret: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    id_token: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct IdClaims {
    email: Option<String>,
    email_verified: Option<bool>,
}

/// The verified email in an ID token. The token comes straight from the
/// token endpoint over TLS, so its signature need not be checked
/// (OpenID Connect Core 3.1.3.7).
fn email_from_id_token(id_token: &str) -> Result<String> {
    let bad = || AuthError::Network("unreadable ID token in token response".into());
    let payload = id_token.split('.').nth(1).ok_or_else(bad)?;
    let raw = BASE64_URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|_| bad())?;
    let claims: IdClaims = serde_json::from_slice(&raw).map_err(|_| bad())?;
    match (claims.email, claims.email_verified) {
        (Some(email), Some(true)) => Ok(email),
        _ => Err(AuthError::Network("ID token has no verified email".into()).into()),
    }
}

impl OAuthClient {
    /// Reads the `client_secret_*.json` file downloaded from Google Cloud.
    pub fn from_file(path: &Path) -> Result<OAuthClient> {
        let raw = std::fs::read(path)?;
        let f: ClientFile = serde_json::from_slice(&raw).map_err(|_| {
            CoreError::Parse("client secret file is not a Google \"installed\" client".into())
        })?;
        Ok(OAuthClient {
            // Not those of the file: they get the user's code and tokens, and
            // someone else may have written the file.
            auth_uri: Url::parse(AUTH_URI).expect("a valid URL"),
            token_uri: Url::parse(TOKEN_URI).expect("a valid URL"),
            client_id: f.installed.client_id,
            client_secret: f.installed.client_secret,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(net_err)?,
        })
    }

    /// Talks to a test server instead of Google.
    #[cfg(feature = "testing")]
    pub fn with_token_uri(mut self, uri: &str) -> OAuthClient {
        self.token_uri = Url::parse(uri).unwrap();
        self
    }

    /// Browser sign-in: opens the consent page via `open_browser`, waits on
    /// a loopback port for the redirect, then exchanges the code.
    pub async fn authorize(&self, open_browser: impl Fn(&Url)) -> Result<Tokens> {
        let (verifier, challenge) = pkce_pair();
        let state = random_token(16);
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let mut url = self.auth_uri.clone();
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", SCOPE)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        open_browser(&url);

        let code = tokio::time::timeout(SIGN_IN_TIMEOUT, wait_for_code(&listener, &state))
            .await
            .map_err(|_| AuthError::Denied("sign-in timed out".into()))??;

        let resp = self
            .post_token(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &redirect),
                ("code_verifier", &verifier),
            ])
            .await?;
        let refresh_token = resp
            .refresh_token
            .clone()
            .ok_or_else(|| AuthError::Network("no refresh_token in token response".into()))?;
        let id_token = resp
            .id_token
            .as_deref()
            .ok_or_else(|| AuthError::Network("no id_token in token response".into()))?;
        let email = email_from_id_token(id_token)?;
        Ok(Tokens {
            refresh_token,
            email,
            access: access_from(resp)?,
        })
    }

    /// A new access token. HTTP 400 `invalid_grant` (revoked or expired
    /// refresh token) maps to [`AuthError::InvalidGrant`].
    pub async fn refresh(&self, refresh_token: &str) -> Result<AccessToken> {
        let resp = self
            .post_token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ])
            .await?;
        access_from(resp)
    }

    async fn post_token(&self, extra: &[(&str, &str)]) -> Result<TokenResponse> {
        let mut form = vec![
            ("client_id", self.client_id.as_str()),
            ("client_secret", self.client_secret.as_str()),
        ];
        form.extend_from_slice(extra);
        let resp = self
            .http
            .post(self.token_uri.clone())
            .form(&form)
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status();
        let body: TokenResponse = resp.json().await.map_err(net_err)?;
        if status == StatusCode::BAD_REQUEST && body.error.as_deref() == Some("invalid_grant") {
            return Err(AuthError::InvalidGrant.into());
        }
        if !status.is_success() {
            let error = body.error.as_deref().unwrap_or("unknown");
            return Err(AuthError::Network(format!("token endpoint: {status} {error}")).into());
        }
        Ok(body)
    }
}

fn access_from(resp: TokenResponse) -> Result<AccessToken> {
    let token = resp
        .access_token
        .ok_or_else(|| AuthError::Network("no access_token in token response".into()))?;
    let expires_in = resp.expires_in.unwrap_or(3600);
    Ok(AccessToken {
        token,
        expires_at: SystemTime::now() + Duration::from_secs(expires_in),
    })
}

fn net_err(e: reqwest::Error) -> CoreError {
    // Without the URL: it is not secret, but keeps messages short.
    AuthError::Network(e.without_url().to_string()).into()
}

/// Serves the loopback redirect until a request carries our `state`.
/// Other requests (favicon, stray or forged ones) get a 404 or 400.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let Some(target) = read_request_target(&mut sock).await else {
            continue;
        };
        let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            respond(&mut sock, "400 Bad Request", "Bad request.").await;
            continue;
        };
        let get = |k: &str| {
            url.query_pairs()
                .find(|(name, _)| name == k)
                .map(|(_, v)| v.into_owned())
        };
        match get("state") {
            None => {
                respond(&mut sock, "404 Not Found", "Not found.").await;
                continue;
            }
            Some(s) if s != state => {
                respond(&mut sock, "400 Bad Request", "Sign-in state did not match.").await;
                continue;
            }
            Some(_) => {}
        }
        if let Some(err) = get("error") {
            respond(
                &mut sock,
                "200 OK",
                "Sign-in was cancelled. You can close this tab.",
            )
            .await;
            return Err(AuthError::Denied(err).into());
        }
        let Some(code) = get("code") else {
            respond(&mut sock, "400 Bad Request", "No authorization code.").await;
            continue;
        };
        respond(
            &mut sock,
            "200 OK",
            "Signed in to Roligmail. You can close this tab.",
        )
        .await;
        return Ok(code);
    }
}

/// The request target of an HTTP request line, e.g. `/?code=...`.
async fn read_request_target(sock: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        let n = tokio::time::timeout(Duration::from_secs(10), sock.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let line = std::str::from_utf8(&buf).ok()?.lines().next()?.to_owned();
    let mut parts = line.split_whitespace();
    (parts.next()? == "GET").then_some(())?;
    parts.next().map(str::to_owned)
}

async fn respond(sock: &mut TcpStream, status: &str, text: &str) {
    let body = format!("<!doctype html><meta charset=utf-8><title>Roligmail</title><p>{text}</p>");
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // The browser may already be gone; nothing to do about it.
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}
