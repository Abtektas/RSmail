mod common;

use common::meta;
use roligmail_core::CoreError;
use roligmail_core::gmail::{ImapOps, SpecialUse};
use roligmail_core::store::Flags;
use roligmail_core::testing::FakeImap;

fn with_mail() -> FakeImap {
    let mut imap = FakeImap::new();
    imap.add(meta(3, 3, 3, Flags::empty(), &["\\Inbox"]));
    imap
}

#[tokio::test]
async fn move_returns_copyuid_and_relocates() {
    let mut imap = with_mail();
    imap.select(SpecialUse::All).await.unwrap();
    let pairs = imap.move_uids(&[3], SpecialUse::Trash).await.unwrap();
    assert_eq!(pairs, vec![(3, 1)]);
    imap.select(SpecialUse::Trash).await.unwrap();
    let found = imap.fetch_meta(1..=1).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].gm_msgid, 3);
    imap.select(SpecialUse::All).await.unwrap();
    assert!(imap.search_all_uids().await.unwrap().is_empty());
    assert_eq!(imap.write_calls(), vec!["MOVE All 3->Trash"]);
}

#[tokio::test]
async fn move_to_all_keeps_other_messages() {
    let mut imap = with_mail();
    imap.add_to(SpecialUse::Trash, meta(9, 9, 9, Flags::empty(), &[]));
    imap.select(SpecialUse::Trash).await.unwrap();
    let pairs = imap.move_uids(&[9], SpecialUse::All).await.unwrap();
    assert_eq!(pairs, vec![(9, 4)]);
    imap.select(SpecialUse::All).await.unwrap();
    assert_eq!(imap.search_all_uids().await.unwrap(), vec![3, 4]);
}

#[tokio::test]
async fn store_labels_reports_answered_uids() {
    let mut imap = with_mail();
    imap.select(SpecialUse::All).await.unwrap();
    let got = imap
        .store_labels(&[3, 99], false, &["\\Inbox"])
        .await
        .unwrap();
    assert_eq!(got, vec![3]);
    let m = imap.fetch_meta(3..=3).await.unwrap();
    assert!(m[0].labels.is_empty());
    assert!(m[0].modseq > 1);
    let got = imap.store_labels(&[3], true, &["\\Inbox"]).await.unwrap();
    assert_eq!(got, vec![3]);
    assert_eq!(imap.fetch_meta(3..=3).await.unwrap()[0].labels, ["\\Inbox"]);
}

#[tokio::test]
async fn store_flags_sets_seen() {
    let mut imap = with_mail();
    imap.select(SpecialUse::All).await.unwrap();
    assert_eq!(
        imap.store_flags(&[3], true, Flags::SEEN).await.unwrap(),
        vec![3]
    );
    assert!(
        imap.fetch_meta(3..=3).await.unwrap()[0]
            .flags
            .contains(Flags::SEEN)
    );
}

#[tokio::test]
async fn expunge_refused_outside_trash() {
    let mut imap = with_mail();
    imap.select(SpecialUse::All).await.unwrap();
    let err = imap.expunge_uids(&[3]).await.unwrap_err();
    assert!(matches!(err, CoreError::Imap(_)));
    assert_eq!(imap.search_all_uids().await.unwrap(), vec![3]);

    imap.move_uids(&[3], SpecialUse::Trash).await.unwrap();
    imap.select(SpecialUse::Trash).await.unwrap();
    imap.expunge_uids(&[1]).await.unwrap();
    assert!(imap.search_all_uids().await.unwrap().is_empty());
}

#[tokio::test]
async fn search_msgid_finds_only_selected_folder() {
    let mut imap = with_mail();
    imap.select(SpecialUse::All).await.unwrap();
    assert_eq!(imap.search_msgid(3).await.unwrap(), Some(3));
    assert_eq!(imap.search_msgid(4).await.unwrap(), None);
    imap.select(SpecialUse::Trash).await.unwrap();
    assert_eq!(imap.search_msgid(3).await.unwrap(), None);
}

#[tokio::test]
async fn fail_command_fails_once() {
    let mut imap = with_mail();
    imap.fail_command("MOVE", CoreError::Throttled);
    imap.select(SpecialUse::All).await.unwrap();
    assert!(matches!(
        imap.move_uids(&[3], SpecialUse::Trash).await,
        Err(CoreError::Throttled)
    ));
    assert_eq!(
        imap.move_uids(&[3], SpecialUse::Trash).await.unwrap().len(),
        1
    );
}
