//! Requests to Microsoft Graph: the token, waiting when it asks us to, and
//! what its errors mean.

use crate::auth::TokenManager;
use crate::{AuthError, CoreError, Result};
use reqwest::{Method, StatusCode, Url};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub(super) const GRAPH: &str = "https://graph.microsoft.com/v1.0";
/// Ids that stay when a message moves or a draft is sent.
const IMMUTABLE_IDS: &str = "IdType=\"ImmutableId\"";
/// Messages in one page of a list.
const PAGE: u32 = 200;
const TIMEOUT: Duration = Duration::from_secs(60);
/// For a request or an answer that holds a whole mail.
const MAIL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// The longest wait that Graph may ask for here; more is up to the caller.
const MAX_WAIT: u64 = 30;
const TRIES: u32 = 3;

pub(super) enum Body {
    None,
    Json(Value),
    /// A whole mail, sent as base64.
    Mime(String),
}

/// An answer of Graph, also one that says no.
pub(super) struct Reply {
    pub status: StatusCode,
    pub body: Vec<u8>,
}

impl Reply {
    fn error(&self) -> (String, String) {
        let v: Value = serde_json::from_slice(&self.body).unwrap_or_default();
        let text = |k: &str| v["error"][k].as_str().unwrap_or_default().to_owned();
        (text("code"), text("message"))
    }

    /// Graph has forgotten the state of a delta query: it starts again.
    pub fn delta_lost(&self) -> bool {
        self.status == StatusCode::GONE
            || (self.status.is_client_error()
                && self.error().0.to_ascii_lowercase().contains("syncstate"))
    }

    /// The error that a refusal stands for. A request that is refused now is
    /// refused the next time too; the rest can be tried again.
    pub fn ok(self) -> Result<Vec<u8>> {
        if self.status.is_success() {
            return Ok(self.body);
        }
        let (code, message) = self.error();
        let text = format!("{code}: {message}");
        Err(match self.status {
            StatusCode::UNAUTHORIZED => AuthError::Network(text).into(),
            // A mailbox that Graph does not serve also answers 404.
            StatusCode::NOT_FOUND | StatusCode::GONE if !code.contains("Mailbox") => {
                CoreError::NotFound
            }
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => CoreError::Throttled,
            s if s.is_client_error() => CoreError::Rejected(text),
            s => CoreError::Imap(format!("Microsoft Graph: {s} {text}")),
        })
    }

    pub fn json(self) -> Result<Value> {
        serde_json::from_slice(&self.ok()?)
            .map_err(|_| CoreError::Imap("Microsoft Graph: no JSON".into()))
    }
}

pub(super) struct Graph {
    base: Url,
    http: reqwest::Client,
    tokens: Arc<TokenManager>,
}

impl Graph {
    pub fn new(base: &str, tokens: Arc<TokenManager>) -> Result<Self> {
        let http = reqwest::Client::builder()
            // The token is for this host only.
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| CoreError::Imap(e.without_url().to_string()))?;
        let base = Url::parse(base).map_err(|e| CoreError::Parse(e.to_string()))?;
        Ok(Self { base, http, tokens })
    }

    /// The address of the account.
    pub fn email(&self) -> &str {
        self.tokens.email()
    }

    pub async fn check_sign_in(&self) -> Result<()> {
        self.tokens.access_token().await.map(drop)
    }

    /// The address of `segments` below `/me`, each escaped.
    pub fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("an https address")
            .push("me")
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    /// A link that Graph gave us to go on with. It gets the token, so it must
    /// lead to the same server.
    pub fn link(&self, link: &str) -> Result<Url> {
        Url::parse(link)
            .ok()
            .filter(|u| u.origin() == self.base.origin())
            .ok_or_else(|| CoreError::Imap("Microsoft Graph: a link to another server".into()))
    }

    pub async fn get(&self, url: Url) -> Result<Reply> {
        self.request(Method::GET, url, &Body::None, TIMEOUT).await
    }

    /// Like [`Graph::get`], for the whole mail.
    pub async fn get_mail(&self, url: Url) -> Result<Reply> {
        self.request(Method::GET, url, &Body::None, MAIL_TIMEOUT)
            .await
    }

    pub async fn send(&self, method: Method, url: Url, body: Body) -> Result<Reply> {
        let timeout = match body {
            Body::Mime(_) => MAIL_TIMEOUT,
            _ => TIMEOUT,
        };
        self.request(method, url, &body, timeout).await
    }

    async fn request(
        &self,
        method: Method,
        url: Url,
        body: &Body,
        timeout: Duration,
    ) -> Result<Reply> {
        let mut renewed = false;
        let mut tries = 0;
        loop {
            let token = self.tokens.access_token().await?;
            let prefer = format!("{IMMUTABLE_IDS}, odata.maxpagesize={PAGE}");
            let request = self
                .http
                .request(method.clone(), url.clone())
                .timeout(timeout)
                .header("Prefer", prefer)
                .bearer_auth(&token);
            let request = match body {
                Body::Json(v) => request.json(v),
                Body::Mime(text) => request
                    .header("Content-Type", "text/plain")
                    .body(text.clone()),
                // Graph refuses a POST that does not say its length.
                Body::None if method == Method::POST => {
                    request.header("Content-Length", "0").body("")
                }
                Body::None => request,
            };
            let answer = request.send().await.map_err(lost)?;
            let status = answer.status();
            let wait = answer
                .headers()
                .get("Retry-After")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
            let body = answer.bytes().await.map_err(lost)?.to_vec();
            if status == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                self.tokens.drop_access_token(&token).await;
                continue;
            }
            tries += 1;
            if status == StatusCode::TOO_MANY_REQUESTS
                && tries < TRIES
                && let Some(wait) = wait.filter(|w| *w <= MAX_WAIT)
            {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            return Ok(Reply { status, body });
        }
    }
}

/// No answer, or half of one. The URL holds ids and stays out of the text.
fn lost(e: reqwest::Error) -> CoreError {
    CoreError::Imap(format!("Microsoft Graph: {}", e.without_url()))
}
