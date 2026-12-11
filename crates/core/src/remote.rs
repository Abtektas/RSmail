//! Fetches remote images for mails the user allowed (main design §7):
//! no cookies, no referrer, images only, public addresses only, bounded
//! size. Every redirect hop is checked again.

use crate::{CoreError, Result};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// False for loopback, private, link-local, shared (CGNAT), unique-local,
/// unspecified, broadcast and multicast addresses.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || a == 0
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80)
        }
    }
}

fn refused(why: impl Into<String>) -> CoreError {
    CoreError::Refused(why.into())
}

pub struct RemoteFetcher {
    allow_private: bool,
}

impl Default for RemoteFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteFetcher {
    pub fn new() -> Self {
        Self {
            allow_private: false,
        }
    }

    /// For tests against a local mock server only.
    #[cfg(feature = "testing")]
    pub fn allowing_loopback() -> Self {
        Self {
            allow_private: true,
        }
    }

    /// Returns the image's MIME type and bytes.
    pub async fn fetch_image(&self, url: &str) -> Result<(String, Vec<u8>)> {
        let mut url = reqwest::Url::parse(url).map_err(|_| refused("not a URL"))?;
        for _ in 0..=MAX_REDIRECTS {
            if !matches!(url.scheme(), "http" | "https") {
                return Err(refused("only http and https"));
            }
            let host = url.host_str().ok_or_else(|| refused("no host"))?.to_owned();
            let port = url.port_or_known_default().unwrap_or(80);
            let addr = self.resolve(&host, port).await?;
            // Pinning the checked address stops DNS from answering
            // differently for the real connection.
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .referer(false)
                .timeout(Duration::from_secs(10))
                .resolve(host.trim_matches(['[', ']']), addr)
                .build()
                .map_err(|e| CoreError::Io(std::io::Error::other(e)))?;
            let mut resp = client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| CoreError::Io(std::io::Error::other(e)))?;
            if resp.status().is_redirection() {
                let loc = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| refused("redirect without location"))?;
                url = url.join(loc).map_err(|_| refused("bad redirect"))?;
                continue;
            }
            if !resp.status().is_success() {
                return Err(refused(format!("status {}", resp.status())));
            }
            let mime = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| {
                    v.split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase()
                })
                .unwrap_or_default();
            if !mime.starts_with("image/") {
                return Err(refused(format!("not an image: {mime}")));
            }
            if resp
                .content_length()
                .is_some_and(|n| n as usize > MAX_BYTES)
            {
                return Err(refused("remote image too large"));
            }
            let mut body = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| CoreError::Io(std::io::Error::other(e)))?
            {
                body.extend_from_slice(&chunk);
                if body.len() > MAX_BYTES {
                    return Err(refused("remote image too large"));
                }
            }
            return Ok((mime, body));
        }
        Err(refused("too many redirects"))
    }

    async fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr> {
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
            .await?
            .collect();
        if addrs.is_empty() {
            return Err(refused("host not found"));
        }
        if !self.allow_private && addrs.iter().any(|a| !is_public(a.ip())) {
            return Err(refused("private address"));
        }
        Ok(addrs[0])
    }
}
