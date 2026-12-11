mod common;

use common::fixture;
use rsmail_core::CoreError;
use rsmail_core::blobs::BlobHash;
use rsmail_core::remote::{RemoteFetcher, is_public};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

#[test]
fn is_public_rejects_private() {
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "192.168.1.1",
        "172.16.0.1",
        "169.254.1.1",
        "100.64.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:127.0.0.1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in ["8.8.8.8", "2a00:1450:4001::1"] {
        assert!(is_public(ip.parse().unwrap()), "{ip}");
    }
}

struct NoTracking;
impl Respond for NoTracking {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        if req.headers.contains_key("cookie") || req.headers.contains_key("referer") {
            return ResponseTemplate::new(400);
        }
        ResponseTemplate::new(200)
            .insert_header("content-type", "image/png")
            .set_body_bytes(vec![1, 2, 3])
    }
}

#[tokio::test]
async fn fetches_image_without_cookies_or_referer() {
    let srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/a.png"))
        .respond_with(NoTracking)
        .mount(&srv)
        .await;
    Mock::given(path("/r"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", format!("{}/a.png", srv.uri())),
        )
        .mount(&srv)
        .await;
    let f = RemoteFetcher::allowing_loopback();
    let (mime, bytes) = f.fetch_image(&format!("{}/r", srv.uri())).await.unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(bytes, vec![1, 2, 3]);
}

#[tokio::test]
async fn rejects_non_image_and_caps_size() {
    let srv = MockServer::start().await;
    Mock::given(path("/h"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("<p>"),
        )
        .mount(&srv)
        .await;
    Mock::given(path("/big"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "image/jpeg")
                .set_body_bytes(vec![0u8; 11 * 1024 * 1024]),
        )
        .mount(&srv)
        .await;
    let f = RemoteFetcher::allowing_loopback();
    assert!(matches!(
        f.fetch_image(&format!("{}/h", srv.uri())).await,
        Err(CoreError::Refused(_))
    ));
    assert!(matches!(
        f.fetch_image(&format!("{}/big", srv.uri())).await,
        Err(CoreError::Refused(_))
    ));
    assert!(matches!(
        f.fetch_image("ftp://x.example/a.png").await,
        Err(CoreError::Refused(_))
    ));
}

#[tokio::test]
async fn refuses_loopback_by_default() {
    let srv = MockServer::start().await;
    Mock::given(path("/a.png"))
        .respond_with(NoTracking)
        .mount(&srv)
        .await;
    let f = RemoteFetcher::new();
    assert!(matches!(
        f.fetch_image(&format!("{}/a.png", srv.uri())).await,
        Err(CoreError::Refused(_))
    ));
    assert!(srv.received_requests().await.unwrap().is_empty());
}

#[test]
fn sender_allow_matches_domain_and_address() {
    let mut f = fixture();
    f.store.allow_sender(f.acct, "shop.no").unwrap();
    f.store.allow_sender(f.acct, "Friend@Mail.com").unwrap();
    assert!(
        f.store
            .sender_allowed(f.acct, "Shop News <news@shop.no>")
            .unwrap()
    );
    assert!(f.store.sender_allowed(f.acct, "friend@mail.com").unwrap());
    assert!(!f.store.sender_allowed(f.acct, "other@mail.com").unwrap());
    assert!(!f.store.sender_allowed(f.acct, "x@evilshop.no").unwrap());
}

#[test]
fn remote_cache_roundtrip() {
    let mut f = fixture();
    assert_eq!(f.store.remote_cached("https://a/b.png").unwrap(), None);
    f.store
        .remote_cache_put("https://a/b.png", "image/png", &BlobHash("ab".into()))
        .unwrap();
    assert_eq!(
        f.store.remote_cached("https://a/b.png").unwrap(),
        Some(("image/png".to_owned(), BlobHash("ab".into())))
    );
}
