mod common;

use common::fixture;
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobHash;
use roligmail_core::remote::{RemoteFetcher, is_public};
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
        "198.18.0.1",
        "198.19.255.255",
        "240.0.0.1",
        "255.255.255.255",
        "64:ff9b::10.0.0.1",
        "64:ff9b:1::1",
        "2002:c0a8:0101::1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "8.8.8.8",
        "198.17.0.1",
        "198.20.0.1",
        "2a00:1450:4001::1",
        "64:ff9b::8.8.8.8",
        "2002:0808:0808::1",
    ] {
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
async fn an_image_with_a_wrong_type_is_known_by_its_bytes() {
    let png = b"\x89PNG\r\n\x1a\n0000".to_vec();
    let srv = MockServer::start().await;
    let serve = |at: &'static str, mime: Option<&'static str>, body: Vec<u8>| {
        let mut r = ResponseTemplate::new(200);
        if let Some(mime) = mime {
            r = r.insert_header("content-type", mime);
        }
        Mock::given(path(at))
            .respond_with(r.set_body_bytes(body))
            .mount(&srv)
    };
    let octets = Some("application/octet-stream");
    serve("/png", octets, png.clone()).await;
    serve("/gif", None, b"GIF89a".to_vec()).await;
    serve("/page", octets, b"<!DOCTYPE html><p>hello".to_vec()).await;
    serve(
        "/svg",
        octets,
        b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
    )
    .await;
    serve("/short", octets, b"\x89P".to_vec()).await;
    serve("/empty", octets, Vec::new()).await;

    let f = RemoteFetcher::allowing_loopback();
    let get = |at: &str| {
        let url = format!("{}{at}", srv.uri());
        let f = &f;
        async move { f.fetch_image(&url).await }
    };
    assert_eq!(get("/png").await.unwrap(), ("image/png".into(), png));
    assert_eq!(get("/gif").await.unwrap().0, "image/gif");
    for at in ["/page", "/svg", "/short", "/empty"] {
        assert!(matches!(get(at).await, Err(CoreError::Refused(_))), "{at}");
    }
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
    assert!(f.store.sender_allowed(f.acct, "news@shop.no").unwrap());
    assert!(f.store.sender_allowed(f.acct, "friend@mail.com").unwrap());
    assert!(!f.store.sender_allowed(f.acct, "other@mail.com").unwrap());
    assert!(!f.store.sender_allowed(f.acct, "x@evilshop.no").unwrap());
}

#[test]
fn sender_allow_never_reads_brackets_in_an_address() {
    let mut f = fixture();
    f.store.allow_sender(f.acct, "shop.no").unwrap();
    f.store.allow_sender(f.acct, "friend@mail.com").unwrap();
    // A quoted local part: the domain is evil.test.
    for addr in [
        "\"x<news@shop.no>\"@evil.test",
        "\"x<friend@mail.com>\"@evil.test",
        // What the parser makes of `<"x<news@shop.no>"@evil.test>`.
        "\"x<news@shop.no",
        // And of `<x@evil.test> <news@shop.no>`.
        "x@evil.testnews@shop.no",
    ] {
        assert!(!f.store.sender_allowed(f.acct, addr).unwrap(), "{addr}");
    }
    // Not an address at all.
    assert!(!f.store.sender_allowed(f.acct, "shop.no").unwrap());
}

#[test]
fn remote_cache_roundtrip() {
    let mut f = fixture();
    assert_eq!(f.store.remote_cached("https://a/b.png").unwrap(), None);
    f.store
        .remote_cache_put("https://a/b.png", "image/png", &BlobHash("ab".into()), 2)
        .unwrap();
    assert_eq!(
        f.store.remote_cached("https://a/b.png").unwrap(),
        Some(("image/png".to_owned(), BlobHash("ab".into())))
    );
}

#[test]
fn remote_cache_trim_drops_oldest_and_frees_unused_blobs() {
    let mut f = fixture();
    let h = |c: char| BlobHash(c.to_string().repeat(64));
    for (url, blob) in [
        ("https://a/1", 'a'),
        ("https://a/2", 'b'),
        ("https://a/3", 'b'),
    ] {
        f.store
            .remote_cache_put(url, "image/png", &h(blob), 40)
            .unwrap();
    }
    f.store
        .remote_cache_put("https://a/4", "image/png", &h('c'), 40)
        .unwrap();
    // Under the limit: nothing goes.
    assert_eq!(f.store.remote_cache_trim(160).unwrap(), vec![]);
    // 160 bytes, limit 100: 1 and 2 go; blob b is still used by 3.
    assert_eq!(f.store.remote_cache_trim(100).unwrap(), vec![h('a')]);
    assert_eq!(f.store.remote_cached("https://a/1").unwrap(), None);
    assert_eq!(f.store.remote_cached("https://a/2").unwrap(), None);
    assert!(f.store.remote_cached("https://a/3").unwrap().is_some());
    assert!(f.store.remote_cached("https://a/4").unwrap().is_some());
    assert_eq!(f.store.remote_cache_trim(0).unwrap(), vec![h('b'), h('c')]);
    assert_eq!(f.store.remote_cached("https://a/4").unwrap(), None);
}
