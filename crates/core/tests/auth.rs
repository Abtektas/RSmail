use roligmail_core::auth::{
    AppPassword, Login, MICROSOFT_SCOPE, MemoryStore, OAuthClient, SecretStore, TokenManager,
    pkce_challenge, pkce_pair, xoauth2_payload,
};
use roligmail_core::{AuthError, CoreError};
use std::io::{Read, Write};
use std::sync::Arc;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client_for(server: &MockServer, dir: &tempfile::TempDir) -> OAuthClient {
    let file = dir.path().join("client_secret.json");
    let json = serde_json::json!({
        "installed": {
            "client_id": "test-client",
            "client_secret": "test-secret",
            // Never used, whoever wrote the file.
            "auth_uri": "https://accounts.example.test/auth",
            "token_uri": "http://accounts.example.test/token",
        }
    });
    std::fs::write(&file, json.to_string()).unwrap();
    OAuthClient::from_file(&file)
        .unwrap()
        .with_token_uri(&format!("{}/token", server.uri()))
}

fn token_response(access: &str, expires_in: u64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "access_token": access, "expires_in": expires_in, "token_type": "Bearer",
    }))
}

#[test]
fn pkce_verifier_length_in_range() {
    let (verifier, challenge) = pkce_pair();
    assert!(
        (43..=128).contains(&verifier.len()),
        "len {}",
        verifier.len()
    );
    assert!(
        verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    );
    assert_eq!(pkce_challenge(&verifier), challenge);
    assert_ne!(pkce_pair().0, verifier);
}

#[test]
fn pkce_challenge_matches_rfc7636_vector() {
    assert_eq!(
        pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn xoauth2_format() {
    assert_eq!(
        xoauth2_payload("a@b.c", "tok"),
        "user=a@b.c\x01auth=Bearer tok\x01\x01"
    );
}

#[tokio::test]
async fn token_manager_refreshes_near_expiry() {
    let server = MockServer::start().await;
    // First refresh: a token with only 60 s left, under the 120 s margin.
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=r1"))
        .respond_with(token_response("t1", 60))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(token_response("t2", 3600))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    secrets.set("refresh_token:a@b.c", "r1").unwrap();
    let tm = TokenManager::new(client_for(&server, &dir), secrets, "a@b.c");
    assert_eq!(tm.access_token().await.unwrap(), "t1");
    assert_eq!(tm.access_token().await.unwrap(), "t2");
    assert_eq!(tm.access_token().await.unwrap(), "t2"); // cached
}

/// On macOS `Instant` stops while the Mac sleeps, so a token judged by it
/// still looks fresh after a night asleep and Gmail refuses it. Expiry must
/// follow the wall clock.
#[tokio::test]
async fn token_expiry_follows_the_wall_clock() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(token_response("t1", 3600))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let before = std::time::SystemTime::now();
    let t = client_for(&server, &dir)
        .refresh("r1")
        .await
        .unwrap()
        .access;
    let left = t.expires_at.duration_since(before).unwrap();
    assert!((3590..=3601).contains(&left.as_secs()), "{left:?}");
}

#[tokio::test]
async fn invalid_grant_maps_to_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "error": "invalid_grant", "error_description": "Token has been expired or revoked."
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let client = client_for(&server, &dir);
    let err = client.refresh("r1").await.unwrap_err();
    assert!(
        matches!(err, CoreError::Auth(AuthError::InvalidGrant)),
        "{err:?}"
    );
}

#[tokio::test]
async fn missing_refresh_token_needs_sign_in() {
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let tm = TokenManager::new(
        client_for(&server, &dir),
        Arc::new(MemoryStore::default()),
        "a@b.c",
    );
    let err = tm.access_token().await.unwrap_err();
    assert!(
        matches!(err, CoreError::Auth(AuthError::InvalidGrant)),
        "{err:?}"
    );
}

/// Plays the browser: follows the redirect to the loopback listener, the
/// way Google would after consent. A stray request comes first.
fn fake_browser(url: &url::Url) {
    let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["scope"], "https://mail.google.com/ openid email");
    assert_eq!(q["access_type"], "offline");
    let redirect = url::Url::parse(&q["redirect_uri"]).unwrap();
    assert_eq!(redirect.host_str(), Some("127.0.0.1"));
    let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
    let state = q["state"].clone();
    std::thread::spawn(move || {
        for target in [
            "/favicon.ico".to_string(),
            format!("/?state={state}&code=c0de&scope=x"),
        ] {
            let mut s = std::net::TcpStream::connect(&addr).unwrap();
            write!(s, "GET {target} HTTP/1.1\r\nHost: {addr}\r\n\r\n").unwrap();
            let mut resp = String::new();
            let _ = s.read_to_string(&mut resp);
        }
    });
}

/// An unsigned ID token: only its payload is read.
fn id_token(claims: serde_json::Value) -> String {
    use base64::Engine;
    let b64 = |v: &serde_json::Value| base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(v.to_string());
    format!(
        "{}.{}.sig",
        b64(&serde_json::json!({"alg": "RS256"})),
        b64(&claims)
    )
}

async fn mount_code_exchange(server: &MockServer, id_token: Option<String>) {
    let mut body = serde_json::json!({
        "access_token": "a1", "expires_in": 3599, "refresh_token": "r1",
        "token_type": "Bearer", "scope": "https://mail.google.com/ openid email",
    });
    if let Some(t) = id_token {
        body["id_token"] = t.into();
    }
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=c0de"))
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn authorize_exchanges_code_with_pkce() {
    let server = MockServer::start().await;
    let token = id_token(serde_json::json!({"email": "me@gmail.com", "email_verified": true}));
    mount_code_exchange(&server, Some(token)).await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let tm = TokenManager::sign_in(
        client_for(&server, &dir),
        secrets.clone(),
        fake_browser,
        |_| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(tm.email(), "me@gmail.com");
    assert_eq!(
        secrets
            .get("refresh_token:me@gmail.com")
            .unwrap()
            .as_deref(),
        Some("r1")
    );
    assert_eq!(tm.access_token().await.unwrap(), "a1");
}

#[tokio::test]
async fn sign_in_needs_verified_email() {
    for token in [
        None,
        Some(id_token(
            serde_json::json!({"email": "me@gmail.com", "email_verified": false}),
        )),
        Some(id_token(serde_json::json!({"sub": "123"}))),
        Some("not-a-jwt".to_string()),
    ] {
        let server = MockServer::start().await;
        mount_code_exchange(&server, token).await;
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemoryStore::default());
        let r = TokenManager::sign_in(
            client_for(&server, &dir),
            secrets.clone(),
            fake_browser,
            |_| Ok(()),
        )
        .await;
        assert!(matches!(r, Err(CoreError::Auth(AuthError::Network(_)))));
        assert_eq!(secrets.get("refresh_token:me@gmail.com").unwrap(), None);
    }
}

const CLIENT_ID: &str = "00000000-1111-2222-3333-444444444444";

fn microsoft_for(server: &MockServer) -> OAuthClient {
    OAuthClient::microsoft(CLIENT_ID, None)
        .unwrap()
        .with_token_uri(&format!("{}/token", server.uri()))
        .with_me_uri(&format!("{}/me", server.uri()))
}

/// Plays the browser at Microsoft, which answers with `answer`.
fn microsoft_browser(answer: &'static str) -> impl Fn(&url::Url) {
    move |url| {
        assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(url.path(), "/organizations/oauth2/v2.0/authorize");
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], CLIENT_ID);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["scope"], MICROSOFT_SCOPE);
        assert_eq!(q["prompt"], "select_account");
        assert!(!q.contains_key("access_type"), "a word of Google");
        let redirect = url::Url::parse(&q["redirect_uri"]).unwrap();
        // Microsoft ignores the port only for this name.
        assert_eq!(redirect.host_str(), Some("localhost"));
        let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
        let state = q["state"].clone();
        std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(&addr).unwrap();
            write!(
                s,
                "GET /?state={state}&{answer} HTTP/1.1\r\nHost: {addr}\r\n\r\n"
            )
            .unwrap();
            let _ = s.read_to_string(&mut String::new());
        });
    }
}

async fn microsoft_sign_in(
    server: &MockServer,
    secrets: &Arc<MemoryStore>,
    answer: &'static str,
) -> roligmail_core::Result<TokenManager> {
    TokenManager::sign_in(
        microsoft_for(server),
        secrets.clone(),
        microsoft_browser(answer),
        |_| Ok(()),
    )
    .await
}

async fn mount_microsoft_code(server: &MockServer, me: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code_verifier="))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "a1", "expires_in": 60, "refresh_token": "r1", "token_type": "Bearer",
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/me"))
        .and(header("authorization", "Bearer a1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(me))
        .mount(server)
        .await;
}

#[tokio::test]
async fn microsoft_signs_in_without_a_secret_and_replaces_the_refresh_token() {
    let server = MockServer::start().await;
    let me = serde_json::json!({
        "mail": "Me@Company.example", "userPrincipalName": "me@company.onmicrosoft.example",
    });
    mount_microsoft_code(&server, me).await;
    for (old, new) in [("r1", "r2"), ("r2", "r3")] {
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains(format!("refresh_token={old}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": format!("a-{new}"), "expires_in": 60, "refresh_token": new,
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let secrets = Arc::new(MemoryStore::default());
    let tm = microsoft_sign_in(&server, &secrets, "code=c0de")
        .await
        .unwrap();
    assert_eq!(tm.email(), "me@company.example");
    let key = "microsoft_refresh_token:me@company.example";
    assert_eq!(secrets.get(key).unwrap().as_deref(), Some("r1"));
    // Each token has less left than the margin, so each call asks for one.
    assert_eq!(tm.access_token().await.unwrap(), "a-r2");
    assert_eq!(tm.access_token().await.unwrap(), "a-r3");
    assert_eq!(secrets.get(key).unwrap().as_deref(), Some("r3"));
    for request in server.received_requests().await.unwrap() {
        let body = String::from_utf8(request.body).unwrap();
        assert!(!body.contains("client_secret"), "{body}");
    }

    // The same address at Google is another sign-in; removing takes both.
    let google = "refresh_token:me@company.example";
    assert_eq!(secrets.get(google).unwrap(), None);
    secrets.set(google, "g").unwrap();
    roligmail_core::auth::forget(&*secrets, "me@company.example").unwrap();
    assert_eq!(secrets.get(key).unwrap(), None);
    assert_eq!(secrets.get(google).unwrap(), None);
}

#[tokio::test]
async fn an_account_without_a_mail_address_is_not_stored() {
    let me = |mail, name| serde_json::json!({"mail": mail, "userPrincipalName": name});
    let server = MockServer::start().await;
    mount_microsoft_code(&server, me(None::<&str>, Some("Me@Company.example"))).await;
    let secrets = Arc::new(MemoryStore::default());
    let tm = microsoft_sign_in(&server, &secrets, "code=c0de")
        .await
        .unwrap();
    assert_eq!(tm.email(), "me@company.example");

    for bad in [me(None, None), me(Some("a b"), None), me(Some(""), None)] {
        let server = MockServer::start().await;
        mount_microsoft_code(&server, bad).await;
        let r = microsoft_sign_in(&server, &secrets, "code=c0de").await;
        assert!(matches!(r, Err(CoreError::Auth(AuthError::Network(_)))));
        assert_eq!(secrets.get("microsoft_refresh_token:").unwrap(), None);
    }
}

#[tokio::test]
async fn what_only_the_organisation_can_change_is_told_apart() {
    let server = MockServer::start().await;
    let secrets = Arc::new(MemoryStore::default());
    let mut errors = Vec::new();
    for answer in [
        "error=access_denied&error_description=AADSTS90094%3a+Administrator+consent",
        "error=access_denied&error_description=AADSTS65004%3a+User+declined",
        "error=access_denied&error_description=the+user+canceled",
        "error=access_denied",
    ] {
        let r = microsoft_sign_in(&server, &secrets, answer).await;
        errors.push(r.err().unwrap().class());
    }
    let denied = "auth denied";
    assert_eq!(errors, ["auth needs_admin 90094", denied, denied, denied]);

    for (error, description, class) in [
        (
            "invalid_grant",
            "AADSTS700082: expired",
            "auth invalid_grant",
        ),
        (
            "interaction_required",
            "AADSTS50076: MFA",
            "auth invalid_grant",
        ),
        ("invalid_grant", "AADSTS50105: x", "auth needs_admin 50105"),
        (
            "interaction_required",
            "AADSTS53003: x",
            "auth needs_admin 53003",
        ),
        ("temporarily_unavailable", "AADSTS90033: x", "auth network"),
    ] {
        let server = MockServer::start().await;
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": error, "error_description": description, "error_codes": [1],
            })))
            .mount(&server)
            .await;
        let e = microsoft_for(&server).refresh("r1").await.unwrap_err();
        assert_eq!(e.class(), class, "{description}");
    }
}

#[test]
fn an_id_cannot_change_the_address_of_the_sign_in() {
    assert!(OAuthClient::microsoft(CLIENT_ID, Some("company.example")).is_ok());
    for bad in ["", "..", "a/b", "a?b", "a#b", "a b", "a%2fb", "ä"] {
        assert!(OAuthClient::microsoft(bad, None).is_err(), "{bad:?}");
        assert!(
            OAuthClient::microsoft(CLIENT_ID, Some(bad)).is_err(),
            "{bad:?}"
        );
    }
}

/// Opens the real sign-in page. Stores nothing.
///
/// ROLIGMAIL_ENTRA_CLIENT=<client id> cargo test -p roligmail-core --test auth \
///   microsoft_sign_in_live -- --ignored --nocapture
#[tokio::test]
#[ignore = "needs an app registration and a person at the browser; run by hand"]
async fn microsoft_sign_in_live() {
    let id = std::env::var("ROLIGMAIL_ENTRA_CLIENT").expect("ROLIGMAIL_ENTRA_CLIENT is set");
    let tenant = std::env::var("ROLIGMAIL_ENTRA_TENANT").ok();
    let client = OAuthClient::microsoft(&id, tenant.as_deref()).unwrap();
    let tokens = client
        .authorize(|url| println!("Open this page:\n{url}"))
        .await
        .unwrap();
    let again = client.refresh(&tokens.refresh_token).await.unwrap();
    assert!(again.refresh_token.is_some());
    println!("signed in, and the token was refreshed");
}

/// On a worker of tokio, as the sync asks.
#[tokio::test]
#[ignore = "touches the real Keychain or Secret Service; run by hand"]
async fn keychain_roundtrip() {
    let k = roligmail_core::auth::KeychainStore::new().unwrap();
    k.set("roligmail-test-key", "v").unwrap();
    assert_eq!(k.get("roligmail-test-key").unwrap().as_deref(), Some("v"));
    k.delete("roligmail-test-key").unwrap();
    assert_eq!(k.get("roligmail-test-key").unwrap(), None);
}

#[test]
fn an_app_password_is_16_lowercase_letters_and_nothing_else_is_taken() {
    let secrets = MemoryStore::default();
    for typed in [
        "abcd efgh ijkl mnop",
        " abcdefghijklmnop\n",
        "abcd\u{a0}efgh\u{a0}ijkl\u{a0}mnop",
    ] {
        let p = AppPassword::parse(typed).unwrap();
        p.store(&secrets, "a@b.c").unwrap();
        let stored = secrets.get("app_password:a@b.c").unwrap();
        assert_eq!(stored.as_deref(), Some("abcdefghijklmnop"), "{typed:?}");
    }
    for typed in [
        "",
        "abcdefghijklmno",
        "abcdefghijklmnopq",
        "Correct-Horse-16",
        "Summer2024Berlin",
        "summer2024berlin",
        "şifreşifreşifre!",
    ] {
        let e = AppPassword::parse(typed).err().unwrap();
        assert!(matches!(e, CoreError::Auth(AuthError::NotAnAppPassword)));
        assert!(typed.is_empty() || !e.to_string().contains(typed));
    }
}

#[tokio::test]
async fn an_app_password_login_reads_the_store_each_time() {
    let secrets = Arc::new(MemoryStore::default());
    let login = Login::AppPassword {
        secrets: secrets.clone(),
        email: "a@b.c".into(),
    };
    let e = login.credential().await.err().unwrap();
    assert!(matches!(e, CoreError::Auth(AuthError::InvalidGrant)));

    let p = AppPassword::parse("abcdefghijklmnop").unwrap();
    p.store(secrets.as_ref(), "a@b.c").unwrap();
    let c = login.credential().await.unwrap();
    assert_eq!(c.mechanism(), "PLAIN");
    assert_eq!(c.payload("a@b.c"), "\0a@b.c\0abcdefghijklmnop");
}

#[tokio::test]
async fn a_refused_account_leaves_no_token() {
    let server = MockServer::start().await;
    let token = id_token(serde_json::json!({"email": "bob@gmail.com", "email_verified": true}));
    mount_code_exchange(&server, Some(token)).await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let refuse = |_: &str| Err(AuthError::OtherAccount("anna@gmail.com".into()).into());
    let r = TokenManager::sign_in(
        client_for(&server, &dir),
        secrets.clone(),
        fake_browser,
        refuse,
    )
    .await;
    assert!(matches!(
        r,
        Err(CoreError::Auth(AuthError::OtherAccount(_)))
    ));
    assert_eq!(secrets.get("refresh_token:bob@gmail.com").unwrap(), None);
}
