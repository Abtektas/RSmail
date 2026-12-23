//! How Gmail treats drafts (F3b, tests T1 to T6 of `docs/f3b-gmail-drafts.md`).
//!
//! Ignored by default; they need the same setup as `live.rs`. Nothing is
//! sent. Every mail they create is addressed to the account itself, has a
//! subject with [`TAG`] and a Message-ID that starts with [`ID_PREFIX`].
//! [`guarded`] checks the subject before any mail is moved.
//!
//! Order: `probe_1_seed`, `probe_2_replace`, then edits of draft A and of
//! the reply draft on the phone, with `probe_3_inspect` after each.
//! `probe_4_cleanup` moves what is left to Trash. `probe_5_purge_one`
//! permanently deletes one of these mails. `probe_6_engine` stands alone.

use roligmail_core::auth::{KeychainStore, OAuthClient, TokenManager};
use roligmail_core::gmail::{GmailSession, ImapOps, SpecialUse};
use roligmail_core::store::{Flags, MessageMeta};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TAG: &str = "Roligmail F3b live draft";
/// Newest UIDs of a folder read without the search index.
const RECENT: u32 = 300;
const ID_PREFIX: &str = "roligmail-f3b-live-";
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/// A session for the account, or `None` when live tests are off. Never opens
/// a sign-in page: the token must be in the Keychain already.
async fn connect() -> Option<(String, GmailSession)> {
    if std::env::var("MAILCLIENT_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set MAILCLIENT_LIVE=1");
        return None;
    }
    let email = std::env::var("MAILCLIENT_EMAIL").expect("set MAILCLIENT_EMAIL");
    let home = std::env::var("HOME").unwrap();
    let client = OAuthClient::from_file(
        &std::path::Path::new(&home).join(".config/mailclient/client_secret.json"),
    )
    .unwrap();
    let tm = TokenManager::new(client, Arc::new(KeychainStore::new().unwrap()), &email);
    let imap = GmailSession::connect(&email, &tm.into()).await.unwrap();
    Some((email, imap))
}

fn new_id(what: &str) -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    format!("{ID_PREFIX}{what}-{}@roligmail.test", t.as_millis())
}

/// The account with a `+tag`, so test mail can only reach the account.
fn plus(email: &str, tag: &str) -> String {
    let (local, domain) = email.split_once('@').unwrap();
    format!("{local}+{tag}@{domain}")
}

fn html_draft(email: &str, id: &str, revision: &str) -> String {
    let bcc = plus(email, "roligmail-bcc");
    format!(
        "From: {email}\r\nTo: {email}\r\nBcc: {bcc}\r\nSubject: {TAG} A\r\n\
         Message-ID: <{id}>\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/related; boundary=\"b1\"\r\n\r\n\
         --b1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <p>Typed text, revision {revision}.</p><p><img src=\"cid:img1@roligmail.test\"></p>\
         <!--rsmail-quote--><p>On Monday, a test wrote:</p>\
         <blockquote class=\"gmail_quote\" style=\"margin:0 0 0 .8ex\">\
         <table><tr><td style=\"color:#c00\">Quoted cell</td></tr></table></blockquote>\r\n\
         --b1\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\n\
         Content-ID: <img1@roligmail.test>\r\n\
         Content-Disposition: inline; filename=\"dot.png\"\r\n\r\n{PNG}\r\n--b1--\r\n"
    )
}

async fn meta(imap: &mut GmailSession, uid: u32) -> MessageMeta {
    let mut m = imap.fetch_meta(uid..=uid).await.unwrap();
    assert_eq!(m.len(), 1, "UID {uid} is gone");
    m.remove(0)
}

/// Every write to an existing mail goes through this check.
async fn guarded(imap: &mut GmailSession, uid: u32) -> MessageMeta {
    let m = meta(imap, uid).await;
    let own = m.subject == format!("{TAG} A")
        || m.subject == format!("{TAG} parent")
        || m.subject == format!("Re: {TAG} parent");
    assert!(own, "UID {uid} is not a test mail; nothing was changed");
    m
}

/// Waits until `id` can be found in `folder` and prints how long it took for
/// the plain header search and for Gmail's own index.
async fn find(imap: &mut GmailSession, folder: SpecialUse, id: &str) -> MessageMeta {
    let start = Instant::now();
    let (mut header, mut index) = (None, None);
    while start.elapsed() < Duration::from_secs(60) && (header.is_none() || index.is_none()) {
        imap.select(folder).await.unwrap();
        if header.is_none()
            && let Some(uid) = imap.search_message_id(id).await.unwrap().first()
        {
            header = Some((*uid, start.elapsed()));
        }
        if index.is_none()
            && !imap
                .search_raw(&format!("rfc822msgid:{id}"))
                .await
                .unwrap()
                .is_empty()
        {
            index = Some(start.elapsed());
        }
        if header.is_none() || index.is_none() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    eprintln!(
        "find in {folder:?}: header search {:?}, rfc822msgid {index:?}",
        header.map(|h| h.1)
    );
    let (uid, _) = header.expect("Message-ID not found by header search");
    meta(imap, uid).await
}

fn show(what: &str, m: &MessageMeta) {
    eprintln!(
        "{what}: subject {:?}\n  msgid {} thrid {} uid {} draft-flag {} labels {:?}\n  message-id {:?}\n  in-reply-to {:?} references {:?}",
        m.subject,
        m.gm_msgid,
        m.gm_thrid,
        m.uid,
        m.flags.contains(Flags::DRAFT),
        m.labels,
        m.message_id,
        m.in_reply_to,
        m.references
    );
}

/// T1, T3 and the "before" half of T4.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; appends test mails"]
async fn probe_1_seed() {
    let Some((email, mut imap)) = connect().await else {
        return;
    };
    assert!(
        find_all(&mut imap, &[SpecialUse::All]).await.is_empty(),
        "test mails exist already: run probe_4_cleanup first"
    );

    let a = new_id("a");
    let raw = html_draft(&email, &a, "1");
    imap.append_draft(raw.as_bytes()).await.unwrap();
    let in_drafts = find(&mut imap, SpecialUse::Drafts, &a).await;
    show("T1 draft A in Drafts", &in_drafts);
    let in_all = find(&mut imap, SpecialUse::All, &a).await;
    show("T1 draft A in All Mail", &in_all);
    assert_eq!(in_drafts.gm_msgid, in_all.gm_msgid);

    let parent = new_id("parent");
    let raw = format!(
        "From: {email}\r\nTo: {email}\r\nSubject: {TAG} parent\r\nMessage-ID: <{parent}>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nParent mail of a test draft.\r\n"
    );
    imap.append_to_inbox(raw.as_bytes()).await.unwrap();
    let parent_meta = find(&mut imap, SpecialUse::All, &parent).await;
    show("T3 parent", &parent_meta);

    let b = new_id("b");
    let raw = format!(
        "From: {email}\r\nTo: {email}\r\nSubject: Re: {TAG} parent\r\nMessage-ID: <{b}>\r\n\
         In-Reply-To: <{parent}>\r\nReferences: <{parent}>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\nReply draft.\r\n"
    );
    imap.append_draft(raw.as_bytes()).await.unwrap();
    let reply = find(&mut imap, SpecialUse::All, &b).await;
    show("T3 reply draft", &reply);
    eprintln!(
        "T3 reply draft joined the thread: {}",
        reply.gm_thrid == parent_meta.gm_thrid
    );
}

/// What Roligmail will do on every upload: append revision 2 of draft A, then
/// move revision 1 to Trash.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; changes test mails"]
async fn probe_2_replace() {
    let Some((email, mut imap)) = connect().await else {
        return;
    };
    let old: Vec<_> = find_all(&mut imap, &[SpecialUse::All])
        .await
        .into_iter()
        .filter(|(_, m)| m.subject == format!("{TAG} A"))
        .collect();
    assert_eq!(old.len(), 1, "need exactly one draft A");
    let old = &old[0].1;

    let id = new_id("a");
    imap.append_draft(html_draft(&email, &id, "2").as_bytes())
        .await
        .unwrap();
    let new = find(&mut imap, SpecialUse::All, &id).await;
    show("replace: new revision", &new);
    eprintln!(
        "replace: same thread as the old revision: {}",
        new.gm_thrid == old.gm_thrid
    );

    let uid = imap
        .search_msgid(old.gm_msgid)
        .await
        .unwrap()
        .expect("old revision in All Mail");
    let checked = guarded(&mut imap, uid).await;
    assert_eq!(checked.gm_msgid, old.gm_msgid);
    let pairs = imap.move_uids(&[uid], SpecialUse::Trash).await.unwrap();
    eprintln!("replace: MOVE from All Mail to Trash, COPYUID {pairs:?}");
    for folder in [SpecialUse::All, SpecialUse::Drafts, SpecialUse::Trash] {
        imap.select(folder).await.unwrap();
        let found = imap.search_msgid(old.gm_msgid).await.unwrap();
        eprintln!("replace: old revision in {folder:?}: {found:?}");
        if folder == SpecialUse::Trash
            && let Some(uid) = found
        {
            show(
                "replace: old revision in Trash",
                &meta(&mut imap, uid).await,
            );
        }
    }
}

/// T2, T4 and T5: read only. Run before and after each edit on the phone.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; read only"]
async fn probe_3_inspect() {
    let Some((_, mut imap)) = connect().await else {
        return;
    };
    let all = [SpecialUse::All, SpecialUse::Drafts, SpecialUse::Trash];
    for (folder, m) in find_all(&mut imap, &all).await {
        show(&format!("{folder:?}"), &m);
        if folder == SpecialUse::Drafts {
            continue; // the same mail as in All Mail
        }
        imap.select(folder).await.unwrap();
        let raw = imap.fetch_raw(m.uid).await.unwrap();
        let text = String::from_utf8_lossy(&raw);
        let parsed = roligmail_core::mime::parse(&raw);
        let html = parsed.html.unwrap_or_default();
        eprintln!(
            "  bcc header {} | quote comment {} | gmail_quote {} | table {} | cid image {}",
            text.lines()
                .take_while(|l| !l.is_empty())
                .any(|l| l.to_ascii_lowercase().starts_with("bcc:")),
            html.contains("<!--rsmail-quote-->"),
            html.contains("gmail_quote"),
            html.contains("<table"),
            html.contains("cid:"),
        );
        for p in &parsed.parts {
            eprintln!(
                "  part {} {:?} cid {:?} {:?}",
                p.mime, p.filename, p.content_id, p.disposition
            );
        }
        eprintln!("  html: {html}\n  text: {:?}", parsed.text);
    }
}

/// Moves every test mail to Trash. Nothing is permanently deleted.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; moves test mails to Trash"]
async fn probe_4_cleanup() {
    let Some((_, mut imap)) = connect().await else {
        return;
    };
    for (_, m) in find_all(&mut imap, &[SpecialUse::All]).await {
        imap.select(SpecialUse::All).await.unwrap();
        let Some(uid) = imap.search_msgid(m.gm_msgid).await.unwrap() else {
            continue;
        };
        assert_eq!(guarded(&mut imap, uid).await.gm_msgid, m.gm_msgid);
        imap.move_uids(&[uid], SpecialUse::Trash).await.unwrap();
        show("cleanup: moved to Trash", &m);
    }
}

/// T6: permanently deletes the one test mail in Trash whose `X-GM-MSGID` is
/// `MAILCLIENT_PURGE_MSGID`, and checks that nothing else left Trash.
#[tokio::test]
#[ignore = "needs MAILCLIENT_LIVE=1 and a real account; permanently deletes one test mail"]
async fn probe_5_purge_one() {
    let Some((_, mut imap)) = connect().await else {
        return;
    };
    let msgid: u64 = std::env::var("MAILCLIENT_PURGE_MSGID")
        .expect("set MAILCLIENT_PURGE_MSGID")
        .parse()
        .unwrap();
    imap.select(SpecialUse::Trash).await.unwrap();
    let uid = imap
        .search_msgid(msgid)
        .await
        .unwrap()
        .expect("not in Trash");
    let m = guarded(&mut imap, uid).await;
    assert_eq!(m.gm_msgid, msgid);
    assert!(
        m.message_id
            .as_deref()
            .is_some_and(|i| i.contains(ID_PREFIX)),
        "not appended by these tests"
    );
    let mut before = imap.search_all_uids().await.unwrap();
    imap.expunge_uids(&[uid]).await.unwrap();
    let after = imap.search_all_uids().await.unwrap();
    before.retain(|u| *u != uid);
    let lost = before.iter().filter(|u| !after.contains(u)).count();
    eprintln!(
        "T6 purged: {}, other mails lost: {lost}",
        !after.contains(&uid)
    );
    imap.select(SpecialUse::All).await.unwrap();
    eprintln!(
        "T6 in All Mail afterwards: {:?}",
        imap.search_msgid(msgid).await.unwrap()
    );
    assert!(!after.contains(&uid) && lost == 0);
}

/// Every test mail in `folders`, checked by its subject. Gmail's search
/// index lags behind a change, so the newest mails are read directly too.
async fn find_all(
    imap: &mut GmailSession,
    folders: &[SpecialUse],
) -> Vec<(SpecialUse, MessageMeta)> {
    let mut out = Vec::new();
    for &folder in folders {
        let top = imap.select(folder).await.unwrap().uidnext.saturating_sub(1);
        let mut found = Vec::new();
        if top > 0 {
            let newest = top.saturating_sub(RECENT - 1).max(1)..=top;
            found = imap.fetch_meta(newest).await.unwrap();
        }
        for uid in imap
            .search_raw(&format!("subject:\"{TAG}\""))
            .await
            .unwrap()
        {
            if found.iter().all(|m| m.uid != uid) {
                found.push(meta(imap, uid).await);
            }
        }
        found.retain(|m| m.subject.contains(TAG));
        found.sort_by_key(|m| m.uid);
        eprintln!("{folder:?}: {} test mails", found.len());
        out.extend(found.into_iter().map(|m| (folder, m)));
    }
    out
}

/// The real engine on one draft of its own: upload, replace, discard. Uses
/// a temporary database, reads no other mail and ends with both revisions
/// in Trash. `drafts::pull` is left out: it would read the user's drafts.
#[tokio::test]
#[ignore = "live: adds a draft and moves it to Trash"]
async fn probe_6_engine() {
    use roligmail_core::blobs::BlobStore;
    use roligmail_core::compose::Draft;
    use roligmail_core::store::Store;
    use roligmail_core::sync::drafts;

    let Some((email, mut imap)) = connect().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let blobs = BlobStore::new(dir.path().join("blobs"));
    let mut store = Store::open(&dir.path().join("mail.db")).unwrap();
    let acct = store.ensure_account(&email).unwrap();
    let later = 4_000_000_000;
    let mut draft = Draft {
        to: vec![email.clone()],
        subject: format!("{TAG} engine ğüş"),
        ..Default::default()
    };
    let mut copies = Vec::new();
    for body in ["one", "two"] {
        draft.html = format!("<p>{body}</p>");
        let saved = store.save_draft(acct, &draft).unwrap();
        (draft.id, draft.rev) = (Some(saved.id), saved.rev);
        let t = Instant::now();
        drafts::push(&mut imap, &mut store, &blobs, acct, &email, later)
            .await
            .unwrap();
        let sync = store.draft_sync(acct, saved.id).unwrap();
        println!("{body}: {sync:?} after {:?}", t.elapsed());
        assert!(sync.synced);
        let linked = store.linked_drafts(acct).unwrap();
        copies.push(linked[0].remote.gm_msgid);
        drafts::empty_trash_list(&mut imap, &mut store, acct, later)
            .await
            .unwrap();
    }
    assert_ne!(copies[0], copies[1]);
    let id = draft.id.unwrap();
    let rev = store.get_draft(acct, id).unwrap().unwrap().rev;
    store.delete_draft(acct, id, rev).unwrap();
    drafts::empty_trash_list(&mut imap, &mut store, acct, later)
        .await
        .unwrap();
    assert!(store.due_draft_trash(acct, later).unwrap().is_empty());
    for id in copies {
        imap.select(SpecialUse::All).await.unwrap();
        assert_eq!(imap.search_msgid(id).await.unwrap(), None);
        imap.select(SpecialUse::Trash).await.unwrap();
        assert!(imap.search_msgid(id).await.unwrap().is_some());
    }
}
