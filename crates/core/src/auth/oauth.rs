//! OAuth 2.0 for installed apps: loopback redirect with PKCE (RFC 7636), at
//! Google and at Microsoft Entra ID.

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

/// Reading, changing and sending the user's own mail with Microsoft Graph, and
/// the address of the account. `offline_access` gives the refresh token.
pub const MICROSOFT_SCOPE: &str = "https://graph.microsoft.com/Mail.ReadWrite https://graph.microsoft.com/Mail.Send https://graph.microsoft.com/User.Read offline_access";

/// Who the user signs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Google,
    Microsoft,
}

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
    /// The account that consented: from the ID token of Google, or as
    /// Microsoft Graph tells it.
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

/// What [`OAuthClient::refresh`] got.
#[derive(Debug)]
pub struct Refreshed {
    pub access: AccessToken,
    /// Microsoft gives a new refresh token each time. It has a lifetime of its
    /// own, so it must replace the stored one.
    pub refresh_token: Option<RefreshToken>,
}

/// A refresh token that no debug output shows.
pub struct RefreshToken(pub String);

impl std::fmt::Debug for RefreshToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// The OAuth client registered in Google Cloud ("Desktop app" type) or in
/// Microsoft Entra ID ("Mobile and desktop applications").
pub struct OAuthClient {
    provider: Provider,
    client_id: String,
    /// Google gives one to a desktop app too. Microsoft refuses it.
    client_secret: Option<String>,
    /// Where Microsoft tells the address of the account.
    me_uri: Url,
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
const MICROSOFT: &str = "https://login.microsoftonline.com";
const ME_URI: &str = "https://graph.microsoft.com/v1.0/me?$select=mail,userPrincipalName";

/// Any company or school, but no private Microsoft account.
const ANY_ORGANISATION: &str = "organizations";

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
    error_description: Option<String>,
}

/// The account as Microsoft Graph describes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Me {
    mail: Option<String>,
    user_principal_name: Option<String>,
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

/// The number in `AADSTS50105: …`, with which Microsoft starts a description.
fn microsoft_code(description: &str) -> Option<u32> {
    let (_, rest) = description.split_once("AADSTS")?;
    let digits = rest.find(|c: char| !c.is_ascii_digit());
    rest[..digits.unwrap_or(rest.len())].parse().ok()
}

/// Whether only the user's organisation can help: it has not approved the app
/// (65001, 90094), has not given it to this user (50105) or blocks it with a
/// policy (53000 to 53003). Signing in again would change nothing.
fn needs_admin(code: u32) -> bool {
    matches!(code, 65001 | 90094 | 50105 | 53000..=53003)
}

/// The error that a description of Microsoft stands for, if it is one that the
/// user should hear about in other words.
fn microsoft_error(description: Option<&str>) -> Option<AuthError> {
    let code = microsoft_code(description?)?;
    needs_admin(code).then_some(AuthError::NeedsAdmin(code))
}

/// Client and tenant ids are GUIDs; a tenant can also be a domain. They become
/// part of a URL, so nothing else is let through.
fn plain_id(id: &str) -> Result<&str> {
    let id = id.trim();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'.';
    if id.bytes().any(|b| b.is_ascii_alphanumeric()) && id.bytes().all(plain) {
        Ok(id)
    } else {
        Err(CoreError::Parse(
            "not a client or tenant id of Microsoft Entra ID".into(),
        ))
    }
}

impl OAuthClient {
    /// The app that is registered in Microsoft Entra ID as `client_id`, a
    /// public client with the redirect `http://localhost`. Without a `tenant`,
    /// people of every organisation can sign in, if the registration lets them.
    pub fn microsoft(client_id: &str, tenant: Option<&str>) -> Result<OAuthClient> {
        let tenant = plain_id(tenant.unwrap_or(ANY_ORGANISATION))?;
        let endpoint = |name| {
            Url::parse(&format!("{MICROSOFT}/{tenant}/oauth2/v2.0/{name}")).expect("a valid URL")
        };
        Ok(OAuthClient {
            provider: Provider::Microsoft,
            client_id: plain_id(client_id)?.to_owned(),
            client_secret: None,
            auth_uri: endpoint("authorize"),
            token_uri: endpoint("token"),
            me_uri: Url::parse(ME_URI).expect("a valid URL"),
            http: http_client()?,
        })
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// Reads the `client_secret_*.json` file downloaded from Google Cloud.
    pub fn from_file(path: &Path) -> Result<OAuthClient> {
        let raw = std::fs::read(path)?;
        let f: ClientFile = serde_json::from_slice(&raw).map_err(|_| {
            CoreError::Parse("client secret file is not a Google \"installed\" client".into())
        })?;
        Ok(OAuthClient {
            provider: Provider::Google,
            me_uri: Url::parse(ME_URI).expect("a valid URL"),
            // Not those of the file: they get the user's code and tokens, and
            // someone else may have written the file.
            auth_uri: Url::parse(AUTH_URI).expect("a valid URL"),
            token_uri: Url::parse(TOKEN_URI).expect("a valid URL"),
            client_id: f.installed.client_id,
            client_secret: Some(f.installed.client_secret),
            http: http_client()?,
        })
    }

    /// Asks a test server instead of Microsoft Graph for the account.
    #[cfg(feature = "testing")]
    pub fn with_me_uri(mut self, uri: &str) -> OAuthClient {
        self.me_uri = Url::parse(uri).unwrap();
        self
    }

    /// Talks to a test server instead of Google or Microsoft.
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
        let port = listener.local_addr()?.port();
        let redirect = match self.provider {
            Provider::Google => format!("http://127.0.0.1:{port}"),
            // Only for this name does Microsoft leave the port open.
            Provider::Microsoft => format!("http://localhost:{port}"),
        };
        let mut url = self.auth_uri.clone();
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("response_type", "code")
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state);
        match self.provider {
            Provider::Google => url
                .query_pairs_mut()
                .append_pair("scope", SCOPE)
                .append_pair("access_type", "offline")
                .append_pair("prompt", "consent"),
            // The browser may be signed in to several accounts.
            Provider::Microsoft => url
                .query_pairs_mut()
                .append_pair("scope", MICROSOFT_SCOPE)
                .append_pair("prompt", "select_account"),
        };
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
        let id_token = resp.id_token.clone();
        let access = access_from(resp)?;
        let email = match self.provider {
            Provider::Google => {
                let id_token = id_token
                    .ok_or_else(|| AuthError::Network("no id_token in token response".into()))?;
                email_from_id_token(&id_token)?
            }
            Provider::Microsoft => self.address_of(&access).await?,
        };
        Ok(Tokens {
            refresh_token,
            email,
            access,
        })
    }

    /// The address of the mailbox that `access` opens. Not from the ID token:
    /// what Microsoft puts there is not checked and can be another address.
    async fn address_of(&self, access: &AccessToken) -> Result<String> {
        let resp = self
            .http
            .get(self.me_uri.clone())
            .bearer_auth(&access.token)
            .send()
            .await
            .map_err(net_err)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(AuthError::Network(format!("account of the token: {status}")).into());
        }
        let me: Me = resp.json().await.map_err(net_err)?;
        let address = me.mail.or(me.user_principal_name).unwrap_or_default();
        if !address.is_ascii() || address.parse::<lettre::Address>().is_err() {
            return Err(AuthError::Network("the account has no mail address".into()).into());
        }
        Ok(address.to_ascii_lowercase())
    }

    /// A new access token. A refresh token that was revoked or has expired
    /// (`invalid_grant`), or that Microsoft wants the user to confirm
    /// (`interaction_required`), maps to [`AuthError::InvalidGrant`].
    pub async fn refresh(&self, refresh_token: &str) -> Result<Refreshed> {
        let mut resp = self
            .post_token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ])
            .await?;
        Ok(Refreshed {
            refresh_token: resp.refresh_token.take().map(RefreshToken),
            access: access_from(resp)?,
        })
    }

    async fn post_token(&self, extra: &[(&str, &str)]) -> Result<TokenResponse> {
        let mut form = vec![("client_id", self.client_id.as_str())];
        if let Some(secret) = &self.client_secret {
            form.push(("client_secret", secret));
        }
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
        if !status.is_success()
            && self.provider == Provider::Microsoft
            && let Some(e) = microsoft_error(body.error_description.as_deref())
        {
            return Err(e.into());
        }
        if status == StatusCode::BAD_REQUEST
            && matches!(
                body.error.as_deref(),
                Some("invalid_grant" | "interaction_required")
            )
        {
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

fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(net_err)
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
                "The sign-in was not completed. You can close this tab.",
            )
            .await;
            // Google sends no such description.
            let known = microsoft_error(get("error_description").as_deref());
            return Err(known.unwrap_or(AuthError::Denied(err)).into());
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
