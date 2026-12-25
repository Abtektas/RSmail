//! Two accounts at work side by side. Both hold the same Gmail ids and the
//! same row ids, so an action that went astray would find something to do.

mod common;

use common::meta;
use roligmail_core::CoreError;
use roligmail_core::accounts::{self, AccountNo};
use roligmail_core::compose::Draft;
use roligmail_core::gmail::SpecialUse;
use roligmail_core::service::MailService;
use roligmail_core::store::{Action, Flags, Scope};
use roligmail_core::testing::{FakeImap, FakeSmtp};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

struct Account {
    imap: FakeImap,
    smtp: FakeSmtp,
    svc: MailService<FakeImap>,
}

fn address(number: AccountNo) -> String {
    format!("user{number}@example.com")
}

fn account(data_dir: &Path, number: u32) -> Account {
    let number = AccountNo::new(number).unwrap();
    let mut imap = FakeImap::new();
    for id in 1..=3u64 {
        imap.add(meta(id, id, id as i64, Flags::empty(), &["\\Inbox"]));
        let html = "<p>hi</p><img src=\"https://a.example/a.png\">";
        let raw = format!("Content-Type: text/html\r\n\r\n{html}");
        imap.set_raw(id as u32, raw.into_bytes());
    }
    let (shared, smtp) = (imap.clone(), FakeSmtp::new());
    let svc = MailService::with_connector(&number.folder(data_dir), &address(number), move || {
        let c = shared.clone();
        async move { Ok::<_, CoreError>(c) }
    })
    .unwrap()
    .with_number(number)
    .with_smtp(Arc::new(smtp.clone()));
    Account { imap, smtp, svc }
}

fn draft(to: &str) -> Draft {
    Draft {
        to: vec![to.into()],
        subject: "Hi".into(),
        html: "<p>hello</p>".into(),
        ..Draft::default()
    }
}

#[tokio::test(start_paused = true)]
async fn an_action_and_a_send_reach_only_their_account() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (account(dir.path(), 1), account(dir.path(), 2));
    assert_eq!(
        accounts::numbers(dir.path()),
        [first.svc.number(), second.svc.number()]
    );
    // Neither sync keeps the other waiting.
    let syncs = [&first, &second].map(|a| a.svc.start_sync().unwrap());
    tokio::time::sleep(Duration::from_secs(60)).await;
    let ids = [&first, &second].map(|a| {
        let saved = a.svc.save_draft(draft("bob@example.com")).unwrap();
        (a.svc.account(), saved.id, saved.rev)
    });
    assert_eq!(ids[0], ids[1], "the same row ids");

    second.svc.act(2, Scope::Mail, Action::Trash).unwrap();
    second.svc.send(ids[1].1, ids[1].2, false, 10).unwrap();
    // The timer of a send follows the clock of the system, which stands still.
    tokio::time::sleep(Duration::from_secs(60)).await;
    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 60;
    first.svc.send_due(later).await.unwrap();
    second.svc.send_due(later).await.unwrap();

    assert_eq!(second.imap.msgids_in(SpecialUse::Trash), [2]);
    assert_eq!(first.imap.msgids_in(SpecialUse::Trash), [0u64; 0]);
    assert!(
        first
            .svc
            .get_thread(2)
            .is_ok_and(|t| t.scope == Scope::Mail)
    );

    let sent = second.smtp.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].from, "user2@example.com");
    assert_eq!(first.smtp.attempts(), 0);
    assert_eq!(first.svc.list_drafts().unwrap().len(), 1, "still a draft");
    for sync in syncs {
        sync.shutdown().await;
    }
}

#[tokio::test]
async fn a_shown_mail_asks_its_own_account_for_images() {
    let dir = tempfile::tempdir().unwrap();
    for number in [1, 2] {
        let a = account(dir.path(), number);
        a.svc.sync_once().await.unwrap();
        a.svc.get_message_body(1).await.unwrap();
        let shown = a.svc.render_message(1, false, true).unwrap().unwrap();
        let address = format!("mail://localhost/remote/{number}-1/0");
        assert!(shown.html.contains(&address), "{}", shown.html);
    }
}

/// What the question before removing an account names.
#[tokio::test]
async fn what_has_not_reached_gmail_is_counted_for_one_account() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (account(dir.path(), 1), account(dir.path(), 2));
    second.svc.sync_once().await.unwrap();
    let unsent = |a: &Account| accounts::unsent(dir.path(), a.svc.number()).unwrap();
    assert_eq!(unsent(&second), accounts::Unsent::default());

    let named = |subject: &str| Draft {
        subject: subject.into(),
        ..draft("bob@example.com")
    };
    second.svc.save_draft(named("Lunch")).unwrap();
    let report = second.svc.save_draft(named("Report")).unwrap();
    second.svc.send(report.id, report.rev, false, 10).unwrap();
    second.svc.act(2, Scope::Mail, Action::Trash).unwrap();
    let left = accounts::Unsent {
        drafts: vec!["Lunch".into()],
        sends: vec!["Report".into()],
        actions: 1,
    };
    assert_eq!(unsent(&second), left);
    assert_eq!(unsent(&first), accounts::Unsent::default());
    let none = AccountNo::new(3).unwrap();
    assert!(accounts::unsent(dir.path(), none).is_err());
}

/// A stopped sync writes nothing more, so its folder can go.
#[tokio::test(start_paused = true)]
async fn an_account_is_removed_beside_one_that_syncs() {
    use roligmail_core::auth::MemoryStore;
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (account(dir.path(), 1), account(dir.path(), 2));
    let syncs = [&first, &second].map(|a| a.svc.start_sync().unwrap());
    let [keep, stop] = syncs;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let number = second.svc.number();
    let remove = || accounts::remove(dir.path(), number, &MemoryStore::default());
    assert!(matches!(remove(), Err(CoreError::SyncBusy)));

    stop.stop().await;
    drop(second);
    remove().unwrap();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(!number.folder(dir.path()).exists());
    assert_eq!(accounts::numbers(dir.path()), [first.svc.number()]);
    assert!(first.svc.get_thread(2).is_ok());
    keep.shutdown().await;
}
