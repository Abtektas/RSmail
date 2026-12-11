//! Tests against the real Gmail account. They are ignored by default and
//! need `MAILCLIENT_LIVE=1`, `MAILCLIENT_EMAIL=<address>` and the OAuth
//! client at `~/.config/mailclient/client_secret.json`. The first run opens
//! the browser for sign-in and keeps the refresh token in the Keychain.
//! They only read, and they print counts, never message content.

use rsmail_core::auth::{KeychainStore, OAuthClient, TokenManager};
use rsmail_core::gmail::{GmailSession, ImapOps, SpecialUse};
use rsmail_core::store::{Store, View};
use std::sync::Arc;

fn live_env() -> Option<String> {
    if std::env::var("MAILCLIENT_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set MAILCLIENT_LIVE=1");
        return None;
    }
    Some(std::env::var("MAILCLIENT_EMAIL").expect("set MAILCLIENT_EMAIL"))
}

async fn tokens(email: &str) -> TokenManager {
    let home = std::env::var("HOME").unwrap();
    let client = || {
        OAuthClient::from_file(
            &std::path::Path::new(&home).join(".config/mailclient/client_secret.json"),
        )
        .unwrap()
    };
    let secrets = Arc::new(KeychainStore::new().unwrap());
    let tm = TokenManager::new(client(), secrets.clone(), email);
    if tm.access_token().await.is_ok() {
        return tm;
    }
    let tm = TokenManager::sign_in(client(), secrets, |url| {
        std::process::Command::new("open")
            .arg(url.as_str())
            .status()
            .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(tm.email(), email, "signed in as another account");
    tm
}

#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account"]
async fn live_initial_sync_smoke() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();

    let info = imap.select(SpecialUse::All).await.unwrap();
    assert!(info.uidvalidity > 0 && info.highestmodseq > 0);
    let hi = info.uidnext - 1;
    let metas = imap
        .fetch_meta(hi.saturating_sub(49).max(1)..=hi)
        .await
        .unwrap();
    assert!(!metas.is_empty());
    assert!(
        metas
            .iter()
            .all(|m| m.gm_msgid > 0 && m.gm_thrid > 0 && m.internal_date > 0)
    );
    // Labels come back unescaped: system labels have one backslash.
    assert!(
        metas
            .iter()
            .flat_map(|m| &m.labels)
            .all(|l| !l.starts_with("\\\\"))
    );

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("live.db")).unwrap();
    let acct = store.ensure_account(&email).unwrap();
    let all = store.ensure_special_folder(acct, "\\All").unwrap();
    store.upsert_messages(acct, all, &metas).unwrap();
    let threads = store.list_threads(acct, View::All, None, 100).unwrap();
    assert!(!threads.is_empty());

    let primary = imap.search_raw("category:primary").await.unwrap();
    let all_uids = imap.search_all_uids().await.unwrap();
    assert!(all_uids.len() >= primary.len());
    for f in [SpecialUse::Junk, SpecialUse::Trash] {
        imap.select(f).await.unwrap();
    }
    eprintln!(
        "live: {} headers, {} threads, {} uids, {} primary",
        metas.len(),
        threads.len(),
        all_uids.len(),
        primary.len()
    );
}
