//! Tests against the real Gmail account. They are ignored by default and
//! need `MAILCLIENT_LIVE=1`, `MAILCLIENT_EMAIL=<address>` and the OAuth
//! client at `~/.config/mailclient/client_secret.json`. The first run opens
//! the browser for sign-in and keeps the refresh token in the Keychain.
//! `live_initial_sync_smoke` only reads and prints counts, never message
//! content. The `live_*` write tests (F2 actions) change one self-sent mail
//! with the subject `Roligmail F2 live test` and no other message; each leaves
//! it back in the Inbox, and prints what it observed.

use roligmail_core::auth::{KeychainStore, Login, OAuthClient, TokenManager};
use roligmail_core::gmail::{GmailSession, ImapOps, SpecialUse};
use roligmail_core::store::{Flags, Store, View};
use std::sync::Arc;

fn live_env() -> Option<String> {
    if std::env::var("MAILCLIENT_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set MAILCLIENT_LIVE=1");
        return None;
    }
    Some(std::env::var("MAILCLIENT_EMAIL").expect("set MAILCLIENT_EMAIL"))
}

async fn tokens(email: &str) -> Login {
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
        return tm.into();
    }
    let tm = TokenManager::sign_in(
        client(),
        secrets,
        |url| {
            std::process::Command::new("open")
                .arg(url.as_str())
                .status()
                .unwrap();
        },
        |_| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(tm.email(), email, "signed in as another account");
    tm.into()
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
    // The same search among a few UIDs, as for new mail.
    if let Some(&last) = primary.last() {
        let found = imap
            .search_raw_in(last..=last, "category:primary")
            .await
            .unwrap();
        assert_eq!(found, vec![last]);
    }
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

const TEST_SUBJECT: &str = "Roligmail F2 live test";

/// Finds the one test mail in All Mail, Spam or Trash, moves it to All Mail
/// if it is elsewhere and makes sure it is in the Inbox. Returns its
/// `X-GM-MSGID` and its All Mail UID, with All Mail selected.
async fn test_mail_home(imap: &mut GmailSession) -> (u64, u32) {
    let mut hits = find_test_mail(imap).await;
    if hits.is_empty() {
        seed_test_mail(imap).await;
        hits = find_test_mail(imap).await;
    }
    assert_eq!(
        hits.len(),
        1,
        "need exactly one self-sent mail with subject {TEST_SUBJECT:?}, found {}",
        hits.len()
    );
    let (folder, uid) = hits[0];
    imap.select(folder).await.unwrap();
    let msgid = imap.fetch_meta(uid..=uid).await.unwrap()[0].gm_msgid;
    if folder != SpecialUse::All {
        let pairs = imap.move_uids(&[uid], SpecialUse::All).await.unwrap();
        eprintln!("live: setup moved the test mail from {folder:?} to All, COPYUID {pairs:?}");
    }
    imap.select(SpecialUse::All).await.unwrap();
    let uid = imap
        .search_msgid(msgid)
        .await
        .unwrap()
        .expect("in All Mail");
    let labels = imap.fetch_meta(uid..=uid).await.unwrap()[0].labels.clone();
    if !labels.iter().any(|l| l == "\\Inbox") {
        imap.store_labels(&[uid], true, &["\\Inbox"]).await.unwrap();
    }
    (msgid, uid)
}

/// Every copy of the test mail in the synced folders, as (folder, UID).
async fn find_test_mail(imap: &mut GmailSession) -> Vec<(SpecialUse, u32)> {
    let query = format!("subject:\"{TEST_SUBJECT}\"");
    let mut hits = Vec::new();
    for folder in SpecialUse::SYNCED {
        imap.select(folder).await.unwrap();
        for uid in imap.search_raw(&query).await.unwrap() {
            hits.push((folder, uid));
        }
    }
    hits
}

/// Puts the test mail in the Inbox with IMAP APPEND (nothing is sent) and
/// gives it the user label `Roligmail-test`, so the label checks have one.
async fn seed_test_mail(imap: &mut GmailSession) {
    let email = std::env::var("MAILCLIENT_EMAIL").unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let raw = format!(
        "From: {email}\r\nTo: {email}\r\nSubject: {TEST_SUBJECT}\r\n\
         Message-ID: <roligmail-f2-live-{}@roligmail.test>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n\
         Test mail for the Roligmail F2 live tests. Safe to delete.\r\n",
        stamp
    );
    imap.append_to_inbox(raw.as_bytes()).await.unwrap();
    imap.select(SpecialUse::All).await.unwrap();
    let query = format!("subject:\"{TEST_SUBJECT}\"");
    // Gmail indexes an appended mail for X-GM-RAW search after a moment.
    let mut uids = Vec::new();
    for _ in 0..10 {
        uids = imap.search_raw(&query).await.unwrap();
        if !uids.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    assert_eq!(uids.len(), 1, "appended test mail not found");
    imap.store_labels(&uids, true, &["Roligmail-test"])
        .await
        .unwrap();
    eprintln!("live: seeded the test mail in the Inbox with label Roligmail-test");
}

/// Labels of the test mail in the selected folder, found by `X-GM-MSGID`.
async fn labels_of(imap: &mut GmailSession, msgid: u64) -> Vec<String> {
    let uid = imap.search_msgid(msgid).await.unwrap().expect("test mail");
    let mut m = imap.fetch_meta(uid..=uid).await.unwrap();
    m.remove(0).labels
}

/// Moves the test mail from the selected folder to `to`, prints the
/// COPYUID answer, selects `to` and returns the new UID and its labels.
async fn move_test_mail(imap: &mut GmailSession, msgid: u64, to: SpecialUse) -> (u32, Vec<String>) {
    let uid = imap.search_msgid(msgid).await.unwrap().expect("test mail");
    let pairs = imap.move_uids(&[uid], to).await.unwrap();
    eprintln!("live: MOVE {uid} -> {to:?}: COPYUID {pairs:?} (empty = none sent)");
    imap.select(to).await.unwrap();
    let new_uid = imap.search_msgid(msgid).await.unwrap().expect("arrived");
    if let Some((_, n)) = pairs.first() {
        assert_eq!(*n, new_uid, "COPYUID disagrees with search");
    }
    (new_uid, labels_of(imap, msgid).await)
}

/// Moves the mail back to All Mail and into the Inbox, and checks that.
async fn restore_to_inbox(imap: &mut GmailSession, msgid: u64) {
    let (uid, labels) = move_test_mail(imap, msgid, SpecialUse::All).await;
    eprintln!("live: back in All Mail, labels {labels:?}");
    imap.store_labels(&[uid], true, &["\\Inbox"]).await.unwrap();
    assert!(labels_of(imap, msgid).await.iter().any(|l| l == "\\Inbox"));
}

#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; changes one test mail"]
async fn live_archive_roundtrip() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();
    let (msgid, uid) = test_mail_home(&mut imap).await;

    let answered = imap
        .store_labels(&[uid], false, &["\\Inbox"])
        .await
        .unwrap();
    assert_eq!(answered, vec![uid]);
    let labels = labels_of(&mut imap, msgid).await;
    eprintln!("live: archived, labels {labels:?}");
    assert!(!labels.iter().any(|l| l == "\\Inbox"));

    let answered = imap.store_labels(&[uid], true, &["\\Inbox"]).await.unwrap();
    assert_eq!(answered, vec![uid]);
    assert!(
        labels_of(&mut imap, msgid)
            .await
            .iter()
            .any(|l| l == "\\Inbox")
    );

    // Seen flag round trip, on the same mail.
    let before = imap.fetch_meta(uid..=uid).await.unwrap()[0].flags;
    let flip = !before.contains(Flags::SEEN);
    imap.store_flags(&[uid], flip, Flags::SEEN).await.unwrap();
    let now = imap.fetch_meta(uid..=uid).await.unwrap()[0].flags;
    assert_eq!(now.contains(Flags::SEEN), flip);
    imap.store_flags(&[uid], !flip, Flags::SEEN).await.unwrap();
    eprintln!("live: archive and Seen round trips ok, in Inbox again");
}

#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; changes one test mail"]
async fn live_trash_and_restore_keeps_labels() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();
    let (msgid, _) = test_mail_home(&mut imap).await;

    let before = labels_of(&mut imap, msgid).await;
    eprintln!("live: labels before Trash {before:?}");
    let (_, in_trash) = move_test_mail(&mut imap, msgid, SpecialUse::Trash).await;
    eprintln!("live: labels in Trash {in_trash:?}");

    // Restore, as the F2 runner does: MOVE to All, then +\Inbox.
    let (uid, restored) = move_test_mail(&mut imap, msgid, SpecialUse::All).await;
    eprintln!("live: labels right after restore {restored:?}");
    let user = |l: &String| !l.starts_with('\\');
    let lost: Vec<_> = before
        .iter()
        .filter(|l| user(l) && !restored.contains(l))
        .collect();
    if before.iter().any(user) {
        eprintln!(
            "live: user labels survive Trash -> All Mail: {}",
            lost.is_empty()
        );
    } else {
        eprintln!("live: test mail has no user label, add one in Gmail web to answer this");
    }
    imap.store_labels(&[uid], true, &["\\Inbox"]).await.unwrap();
    assert!(
        labels_of(&mut imap, msgid)
            .await
            .iter()
            .any(|l| l == "\\Inbox")
    );
}

#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; changes one test mail"]
async fn live_spam_and_not_spam() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();
    let (msgid, _) = test_mail_home(&mut imap).await;

    let (_, in_junk) = move_test_mail(&mut imap, msgid, SpecialUse::Junk).await;
    eprintln!(
        "live: labels in Junk {in_junk:?}; shown as spam: {}",
        in_junk.iter().any(|l| l == "\\Spam")
    );
    restore_to_inbox(&mut imap, msgid).await;
}

#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; changes one test mail"]
async fn live_copyuid_from_trash() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();
    let (msgid, _) = test_mail_home(&mut imap).await;

    // move_test_mail prints whether COPYUID came for each direction; the
    // second MOVE (Trash -> All) is the one that matters here.
    move_test_mail(&mut imap, msgid, SpecialUse::Trash).await;
    restore_to_inbox(&mut imap, msgid).await;
}

/// IDLE latency probe (hardening acceptance): appends `MAILCLIENT_PROBES`
/// (default 5) mails with the subject `Roligmail IDLE probe <n>` to the Inbox,
/// 45 s apart, and prints the wall-clock time of each APPEND in ms. Run
/// `mailctl sync` with timestamped output next to it and compare.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; appends test mails"]
async fn live_idle_probe() {
    let Some(email) = live_env() else { return };
    let tm = tokens(&email).await;
    let mut imap = GmailSession::connect(&email, &tm).await.unwrap();
    let n: u32 = std::env::var("MAILCLIENT_PROBES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    for k in 1..=n {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let raw = format!(
            "From: {email}\r\nTo: {email}\r\nSubject: Roligmail IDLE probe {k}\r\n\
             Message-ID: <roligmail-idle-probe-{}-{k}@roligmail.test>\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\r\n\
             IDLE latency probe for Roligmail. Safe to delete.\r\n",
            now.as_secs()
        );
        imap.append_to_inbox(raw.as_bytes()).await.unwrap();
        let done = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        println!(
            "probe {k}: append start {} ms, append done {} ms",
            now.as_millis(),
            done.as_millis()
        );
        if k < n {
            tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        }
    }
}

/// Sends one mail to the account itself and finds it by Message-ID.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account"]
async fn live_smtp_send_to_self() {
    use roligmail_core::blobs::BlobStore;
    use roligmail_core::compose::mime::build;
    use roligmail_core::compose::{Draft, DraftKind};
    use roligmail_core::smtp::{GmailSmtp, SmtpSender};

    let Some(email) = live_env() else { return };
    let tm = Arc::new(tokens(&email).await);
    let dir = tempfile::tempdir().unwrap();
    let blobs = BlobStore::new(dir.path().join("blobs"));
    let draft = Draft {
        id: None,
        kind: DraftKind::New,
        to: vec![email.clone()],
        cc: vec![],
        bcc: vec![],
        subject: "Roligmail F3 live send".into(),
        html: "<p>Roligmail F3 live send test.</p>".into(),
        text: String::new(),
        in_reply_to: None,
        references: None,
        forward_of: None,
        attachments: vec![],
        updated_at: 0,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let built = build(&draft, &email, &blobs, now).unwrap();
    GmailSmtp::new(tm.clone(), email.clone())
        .send(&email, &built.envelope, &built.raw)
        .await
        .unwrap();

    let mut imap = GmailSession::connect(&email, tm.as_ref()).await.unwrap();
    imap.select(SpecialUse::All).await.unwrap();
    let key = format!("rfc822msgid:{}", built.message_id.trim_matches(['<', '>']));
    for _ in 0..30 {
        if !imap.search_raw(&key).await.unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    panic!("sent mail not found in Gmail within 30 s");
}
