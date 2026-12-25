mod common;

use common::meta;
use roligmail_core::CoreError;
use roligmail_core::compose::{Draft, DraftKind};
use roligmail_core::events::CoreEvent;
use roligmail_core::service::{MailService, Show, UNDO_SEND_SECS};
use roligmail_core::store::{Action, Category, Flags, Scope, Store, View};
use roligmail_core::summary::{Length, Options};
use roligmail_core::testing::{FakeImap, FakeSmtp};
use roligmail_core::translate::Outcome;
use std::sync::Arc;
use std::time::Duration;

fn mailbox() -> FakeImap {
    let mut fake = FakeImap::new();
    for i in 1..=3u64 {
        fake.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
        fake.set_raw(
            i as u32,
            format!("From: a@example.com\r\nSubject: Subject {i}\r\n\r\nBody number {i}\r\n")
                .into_bytes(),
        );
    }
    fake
}

fn service(dir: &tempfile::TempDir, fake: &FakeImap) -> MailService<FakeImap> {
    let shared = fake.clone();
    MailService::with_connector(dir.path(), "user@example.com", move || {
        let c = shared.clone();
        async move { Ok::<_, CoreError>(c) }
    })
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn list_after_sync_returns_threads() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    let handle = svc.start_sync().unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let threads = svc
        .list_threads(View::Inbox(Category::Primary), None, 50)
        .unwrap();
    assert_eq!(
        threads.iter().map(|t| t.thrid).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    let detail = svc.get_thread(2).unwrap();
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].subject, "Subject 2");
    handle.shutdown().await;
    assert!(svc.health().unwrap().last_success_at.is_some());
}

#[tokio::test]
async fn get_message_body_fetches_on_demand() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert!(
        fake.fetch_raw_uids().is_empty(),
        "sync_once fetches headers only"
    );
    let body = svc.get_message_body(2).await.unwrap();
    assert!(body.text.unwrap().contains("Body number 2"));
    assert_eq!(fake.fetch_raw_uids(), vec![2]);
    // Second time it comes from the blob store.
    svc.get_message_body(2).await.unwrap();
    assert_eq!(fake.fetch_raw_uids(), vec![2]);
    // A lost file is downloaded again.
    std::fs::remove_dir_all(dir.path().join("blobs")).unwrap();
    let body = svc.get_message_body(2).await.unwrap();
    assert!(body.text.unwrap().contains("Body number 2"));
    assert_eq!(fake.fetch_raw_uids(), vec![2, 2]);
    svc.get_message_body(2).await.unwrap();
    assert_eq!(fake.fetch_raw_uids(), vec![2, 2]);
}

#[tokio::test]
async fn search_falls_back_to_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_search_result("from:boss has:attachment", &[3]);
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let local = svc.search_local("subject 1", 10).unwrap();
    assert_eq!(
        local.iter().map(|h| h.gm_msgid).collect::<Vec<_>>(),
        vec![1]
    );
    let hit: Vec<_> = local[0]
        .subject
        .iter()
        .filter(|s| s.hit)
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(hit, vec!["Subject", "1"]); // two words, two marks
    // Gmail's own search answers what local search cannot.
    let server = svc
        .search_server("from:boss has:attachment", 10, &[])
        .await
        .unwrap();
    assert_eq!(
        server.iter().map(|h| h.gm_msgid).collect::<Vec<_>>(),
        vec![3]
    );
}

#[tokio::test]
async fn server_only_skips_local() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert!(
        svc.search_local("older_than:1y subject", 10)
            .unwrap()
            .is_empty()
    );
    assert!(svc.search_local("   ", 10).unwrap().is_empty());
}

#[tokio::test]
async fn server_hits_exclude_shown_threads() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_search_result("label:x", &[2, 3]);
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let server = svc.search_server("label:x", 10, &[2]).await.unwrap();
    assert_eq!(server.iter().map(|h| h.thrid).collect::<Vec<_>>(), vec![3]);
}

#[tokio::test(start_paused = true)]
async fn readonly_open_does_not_block_writer() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    for i in 4..=600u64 {
        fake.add(meta(i, i, i as i64, Flags::empty(), &["\\Inbox"]));
    }
    let svc = service(&dir, &fake);
    let handle = svc.start_sync().unwrap();
    let reader = Store::open_readonly(&svc.db_path()).unwrap();
    for _ in 0..20 {
        reader
            .list_threads(svc.account(), View::All, None, 100)
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        reader
            .list_threads(svc.account(), View::All, None, 1000)
            .unwrap()
            .len(),
        600
    );
    handle.shutdown().await;
}

#[test]
fn lock_released_on_drop_and_exclusive() {
    use roligmail_core::lock::SyncLock;
    let dir = tempfile::tempdir().unwrap();
    let first = SyncLock::acquire(dir.path()).unwrap();
    assert!(matches!(
        SyncLock::acquire(dir.path()),
        Err(CoreError::SyncBusy)
    ));
    drop(first);
    SyncLock::acquire(dir.path()).unwrap();
}

#[tokio::test(start_paused = true)]
async fn start_sync_twice_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    let handle = svc.start_sync().unwrap();
    assert!(matches!(svc.start_sync(), Err(CoreError::SyncBusy)));
    assert!(matches!(svc.sync_once().await, Err(CoreError::SyncBusy)));
    drop(handle);
    svc.sync_once().await.unwrap();
}

mod reader {
    use super::*;
    use roligmail_core::gmail::SpecialUse;

    fn corpus(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/corpus/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    /// Inbox newsletter (msgid 20), inline-image mail (21), spam newsletter (22).
    fn reader_box() -> FakeImap {
        let mut fake = FakeImap::new();
        let mut news = meta(20, 20, 20, Flags::empty(), &["\\Inbox"]);
        news.from = "Shop <news@shop.no>".into();
        fake.add(news);
        fake.set_raw(20, corpus("newsletter.eml"));
        fake.add(meta(21, 21, 21, Flags::empty(), &["\\Inbox"]));
        fake.set_raw(21, corpus("apple-inline-image.eml"));
        fake.add_to(SpecialUse::Junk, meta(22, 22, 22, Flags::empty(), &[]));
        fake.set_raw(22, corpus("newsletter.eml"));
        fake
    }

    #[tokio::test]
    async fn cached_body_none_until_downloaded() {
        let dir = tempfile::tempdir().unwrap();
        let fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        assert!(svc.cached_body(20).unwrap().is_none());
        assert!(svc.render_message(20, false, false).unwrap().is_none());
        svc.get_message_body(20).await.unwrap();
        assert!(svc.cached_body(20).unwrap().is_some());
    }

    /// The newsletter with Gmail's own `Authentication-Results` on top,
    /// then `forged` headers the sender wrote.
    fn authenticated_newsletter(dmarc: &str, forged: &str) -> Vec<u8> {
        let mut raw = format!(
            "Authentication-Results: mx.google.com;\r\n       dmarc={dmarc} (p=NONE sp=NONE dis=NONE) header.from=example.com\r\n{forged}"
        )
        .into_bytes();
        raw.extend(corpus("newsletter.eml"));
        raw
    }

    #[tokio::test]
    async fn allowed_sender_renders_remote() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = reader_box();
        fake.set_raw(20, authenticated_newsletter("pass", ""));
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        svc.get_message_body(20).await.unwrap();
        let r = svc.render_message(20, false, false).unwrap().unwrap();
        assert!(r.remote_count > 0 && r.remote_urls.is_empty());
        // The `From:` of newsletter.eml.
        svc.allow_sender("example.com").unwrap();
        let r = svc.render_message(20, false, false).unwrap().unwrap();
        assert!(!r.remote_urls.is_empty());
    }

    /// `<` and `>` in a quoted local part or a bare display name must not
    /// pass for an allowed sender.
    #[tokio::test]
    async fn hostile_from_never_matches_allowed_sender() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = reader_box();
        let news = String::from_utf8(corpus("newsletter.eml")).unwrap();
        let hostile = [
            // What sync stores for these, as `format_mailbox` writes it.
            (
                30,
                "\"x<news@shop.no>\"@evil.test",
                "From: \"x<news@shop.no>\"@evil.test",
            ),
            (31, "Shop <news@shop.no>", "From: \"Shop <news@shop.no>\""),
            // The parser reads an allowed address out of this one.
            (
                32,
                "",
                "From: =?utf-8?q?Shop_\"?= <news@shop.no>,\" <x@evil.test>",
            ),
        ];
        for (id, stored, header) in hostile {
            let mut m = meta(id, id, id as i64, Flags::empty(), &["\\Inbox"]);
            m.from = stored.into();
            fake.add(m);
            fake.set_raw(
                id as u32,
                news.replacen("From: Sender <sender@example.com>", header, 1)
                    .into_bytes(),
            );
        }
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        svc.allow_sender("shop.no").unwrap();
        svc.allow_sender("news@shop.no").unwrap();
        for (id, _, header) in hostile {
            svc.get_message_body(id).await.unwrap();
            let r = svc.render_message(id, false, false).unwrap().unwrap();
            assert!(r.remote_count > 0 && r.remote_urls.is_empty(), "{header}");
        }
    }

    #[tokio::test]
    async fn allowed_sender_spoofed_stays_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = reader_box();
        // 20 claims the allowed sender with no authentication; 23 failed
        // Gmail's DMARC check and forges a pass of its own below it.
        let mut spoof = meta(23, 23, 23, Flags::empty(), &["\\Inbox"]);
        spoof.from = "Shop <news@shop.no>".into();
        fake.add(spoof);
        fake.set_raw(
            23,
            authenticated_newsletter(
                "fail",
                "Authentication-Results: mx.google.com; dmarc=pass header.from=example.com\r\n",
            ),
        );
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        // The `From:` of newsletter.eml, so only authentication can block.
        svc.allow_sender("example.com").unwrap();
        for id in [20, 23] {
            svc.get_message_body(id).await.unwrap();
            let r = svc.render_message(id, false, false).unwrap().unwrap();
            assert!(r.remote_count > 0 && r.remote_urls.is_empty(), "{id}");
            assert!(
                matches!(svc.remote_image(id, 0).await, Err(CoreError::Refused(_))),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn spam_never_allows_remote() {
        let dir = tempfile::tempdir().unwrap();
        let fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        svc.get_message_body(22).await.unwrap();
        let r = svc.render_message(22, false, true).unwrap().unwrap();
        assert!(r.remote_count > 0 && r.remote_urls.is_empty());
        assert!(matches!(
            svc.remote_image(22, 0).await,
            Err(CoreError::Refused(_))
        ));
    }

    #[tokio::test]
    async fn remote_image_needs_an_allowing_render() {
        use roligmail_core::blobs::BlobStore;
        let dir = tempfile::tempdir().unwrap();
        let fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        svc.get_message_body(20).await.unwrap();
        // Cache image 0 so the allowed call needs no network.
        let parsed = svc.cached_body(20).unwrap().unwrap();
        let url = roligmail_core::render::remote_urls(&parsed).remove(0);
        let h = BlobStore::new(dir.path().join("remote"))
            .put(b"GIF89a")
            .unwrap();
        Store::open(&svc.db_path())
            .unwrap()
            .remote_cache_put(&url, "image/gif", &h, 6)
            .unwrap();
        assert!(matches!(
            svc.remote_image(20, 0).await,
            Err(CoreError::Refused(_))
        ));
        svc.render_message(20, false, false).unwrap();
        assert!(matches!(
            svc.remote_image(20, 0).await,
            Err(CoreError::Refused(_))
        ));
        svc.render_message(20, false, true).unwrap();
        let image = ("image/gif".to_owned(), b"GIF89a".to_vec());
        assert_eq!(svc.remote_image(20, 0).await.unwrap(), image);
        // A translation that is only prepared changes nothing for the page
        // that is shown.
        svc.translate_message(20, Show::default(), ("nb", "en"), &mut |texts| {
            Ok(Outcome::Done(texts.to_vec()))
        })
        .unwrap();
        assert_eq!(svc.remote_image(20, 0).await.unwrap(), image);

        let storage = svc.storage().unwrap();
        assert_eq!(storage.kept.image_bytes, 6);
        assert_eq!(storage.kept.translations, 1);
        // A row of an older build has no size.
        Store::open(&svc.db_path())
            .unwrap()
            .remote_cache_put(&url, "image/gif", &h, 0)
            .unwrap();
        assert!(storage.kept.messages > 0);
        assert!(storage.database_bytes > 0 && storage.mail_bytes > 0);
        svc.clear_images().unwrap();
        svc.clear_translations().unwrap();
        let storage = svc.storage().unwrap();
        assert_eq!(storage.kept.image_bytes, 0);
        assert_eq!(storage.kept.translations, 0);
        assert!(!BlobStore::new(dir.path().join("remote")).exists(&h));
        assert!(svc.cached_body(20).unwrap().is_some());
    }

    #[tokio::test]
    async fn images_can_always_show_but_never_in_spam() {
        let dir = tempfile::tempdir().unwrap();
        let fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        for id in [20, 22] {
            svc.get_message_body(id).await.unwrap();
        }
        let shown = |id| {
            let r = svc.render_message(id, false, false).unwrap().unwrap();
            !r.remote_urls.is_empty()
        };
        assert!(!shown(20));
        svc.always_show_images(true);
        assert!(shown(20) && !shown(22));
        svc.always_show_images(false);
        assert!(!shown(20));
    }

    #[test]
    fn an_allowed_sender_can_be_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir, &FakeImap::new());
        svc.allow_sender("b@x.no").unwrap();
        svc.allow_sender("A@x.no").unwrap();
        assert_eq!(svc.allowed_senders().unwrap(), ["a@x.no", "b@x.no"]);
        svc.forget_sender("a@x.no").unwrap();
        assert_eq!(svc.allowed_senders().unwrap(), ["b@x.no"]);
    }

    #[tokio::test]
    #[cfg_attr(
        not(target_os = "macos"),
        ignore = "needs the language detection of macOS"
    )]
    async fn a_mail_is_summarised_once_and_spam_never() {
        let text = "The boat house needs a new roof before the winter, and the board has asked three firms for a price. ".repeat(5);
        let raw = format!("From: Ann <ann@x.no>\r\nSubject: Roof\r\n\r\n{text}\r\n");
        let dir = tempfile::tempdir().unwrap();
        let mut fake = reader_box();
        fake.set_raw(20, raw.clone().into_bytes());
        fake.set_raw(22, raw.into_bytes());
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        for (id, expected) in [(20, true), (22, false)] {
            let parsed = svc.get_message_body(id).await.unwrap();
            let expects = svc.expects_summary(id, &parsed, Options::default());
            assert_eq!(expects.unwrap(), expected);
        }
        let mut asked = 0;
        let mut ask = |id, answer: Result<Outcome<String>, CoreError>| {
            let mut answer = Some(answer);
            svc.summarize_message(id, &text, Options::default(), &mut |r| {
                asked += 1;
                assert!(r.mail.contains("three firms"));
                answer.take().unwrap()
            })
        };
        let done = |t: &str| Ok(Outcome::Done(t.to_owned()));
        assert_eq!(ask(22, done("Spam")).unwrap(), None);

        // Nothing is kept of a refusal, a cancel or an answer of no use.
        assert!(ask(20, Err(CoreError::Summarize)).is_err());
        let cancelled = Outcome::Stopped(roligmail_core::translate::Stopped::Cancelled);
        assert_eq!(ask(20, Ok(cancelled)).unwrap(), None);
        assert_eq!(ask(20, done(" \n")).unwrap(), None);
        assert_eq!(ask(20, done(&"long ".repeat(200))).unwrap(), None);
        assert_eq!(svc.kept_summary(20, Options::default()).unwrap(), None);

        let first = ask(20, done("Ann writes\nabout the roof. ")).unwrap();
        assert_eq!(first.as_deref(), Some("Ann writes about the roof."));
        assert_eq!(ask(20, done("Again")).unwrap(), first);
        assert_eq!(svc.kept_summary(20, Options::default()).unwrap(), first);
        assert_eq!(asked, 5);

        // Other options, another summary.
        let long = Options {
            length: Length::Long,
            ..Options::default()
        };
        assert_eq!(svc.kept_summary(20, long).unwrap(), None);
        assert_eq!(svc.storage().unwrap().kept.summaries, 1);
        svc.clear_summaries().unwrap();
        assert_eq!(svc.kept_summary(20, Options::default()).unwrap(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_body_fetch_times_out_and_reconnects() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        fake.set_fetch_delay(Duration::from_secs(3600));
        let started = tokio::time::Instant::now();
        assert!(svc.get_message_body(20).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(60));
        fake.set_fetch_delay(Duration::ZERO);
        svc.get_message_body(20).await.unwrap();
    }

    #[tokio::test]
    async fn attachment_returns_part_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let fake = reader_box();
        let svc = service(&dir, &fake);
        svc.sync_once().await.unwrap();
        let parsed = svc.get_message_body(21).await.unwrap();
        let part = parsed.parts.first().expect("inline image part");
        let (info, bytes) = svc.attachment(21, part.idx).unwrap();
        assert_eq!(info, *part);
        assert_eq!(
            bytes,
            roligmail_core::mime::part_bytes(&corpus("apple-inline-image.eml"), part.idx).unwrap()
        );
        assert!(matches!(svc.attachment(21, 999), Err(CoreError::NotFound)));
    }
}

#[tokio::test]
async fn act_emits_threads_changed_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let mut rx = svc.subscribe();
    let token = svc.act(2, Scope::Mail, Action::Archive).unwrap();
    assert_eq!(token.0.len(), 1);
    assert_eq!(rx.try_recv().unwrap(), CoreEvent::ThreadsChanged(vec![2]));
    let inbox = svc
        .list_threads(View::Inbox(Category::Primary), None, 50)
        .unwrap();
    assert!(inbox.iter().all(|t| t.thrid != 2));
    assert_eq!(svc.health().unwrap().pending_ops, 1);
    // Nothing reached the server yet; the next sync does it.
    assert!(fake.write_calls().is_empty());
    svc.sync_once().await.unwrap();
    assert_eq!(fake.write_calls().len(), 1);
    assert_eq!(svc.health().unwrap().pending_ops, 0);
    assert_eq!(svc.get_thread(2).unwrap().scope, Scope::Mail);
}

#[tokio::test]
async fn undo_after_the_op_finished() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let token = svc.act(2, Scope::Mail, Action::Archive).unwrap();
    svc.sync_once().await.unwrap();
    svc.undo(token).unwrap();
    assert_eq!(svc.health().unwrap().pending_ops, 1);
    svc.sync_once().await.unwrap();
    assert_eq!(fake.write_calls().len(), 2);
    let inbox = svc
        .list_threads(View::Inbox(Category::Primary), None, 50)
        .unwrap();
    assert!(inbox.iter().any(|t| t.thrid == 2));
}

#[tokio::test]
async fn sync_once_sends_an_action_left_running() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let token = svc.act(2, Scope::Mail, Action::Archive).unwrap();
    // A run that was killed while it sent the action.
    Store::open(&svc.db_path())
        .unwrap()
        .start_op(token.0[0])
        .unwrap();
    svc.sync_once().await.unwrap();
    assert_eq!(fake.write_calls().len(), 1);
    assert_eq!(svc.health().unwrap().pending_ops, 0);
}

#[tokio::test]
async fn mark_read_queues_seen() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    svc.mark_read(3).unwrap();
    assert!(
        svc.get_thread(3).unwrap().messages[0]
            .flags
            .contains(Flags::SEEN)
    );
    assert_eq!(svc.health().unwrap().pending_ops, 1);
    svc.sync_once().await.unwrap();
    assert_eq!(fake.write_calls().len(), 1);
    assert!(
        fake.write_calls()[0].starts_with("STORE_FLAGS"),
        "{:?}",
        fake.write_calls()
    );
    // Nothing unread left: no second op.
    svc.mark_read(3).unwrap();
    assert_eq!(svc.health().unwrap().pending_ops, 0);
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn hello() -> Draft {
    Draft {
        to: vec!["bob@example.com".into()],
        subject: "Hi".into(),
        html: "<p>hello</p>".into(),
        ..Draft::default()
    }
}

#[tokio::test]
async fn send_goes_out_on_next_pass_after_window() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let smtp = FakeSmtp::new();
    let svc = service(&dir, &fake).with_smtp(Arc::new(smtp.clone()));
    let id = svc.save_draft(hello()).unwrap().id;
    let t0 = now();
    svc.send(id, 1, false, UNDO_SEND_SECS).unwrap();
    assert!(svc.list_drafts().unwrap().is_empty(), "hidden while queued");
    assert_eq!(svc.send_due(t0 + 5).await.unwrap(), 0);
    assert!(smtp.sent().is_empty());
    assert_eq!(svc.send_due(t0 + 11).await.unwrap(), 1);
    let sent = smtp.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].from, "user@example.com");
    assert_eq!(sent[0].rcpt, ["bob@example.com"]);
    assert!(svc.get_draft(id).unwrap().is_none());
}

#[tokio::test]
async fn cancel_send_brings_draft_back() {
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let smtp = FakeSmtp::new();
    let svc = service(&dir, &fake).with_smtp(Arc::new(smtp.clone()));
    let id = svc.save_draft(hello()).unwrap().id;
    let out = svc.send(id, 1, false, UNDO_SEND_SECS).unwrap();
    assert!(svc.cancel_send(out).unwrap());
    assert_eq!(svc.send_due(now() + 60).await.unwrap(), 0);
    assert!(smtp.sent().is_empty());
    assert_eq!(svc.list_drafts().unwrap().len(), 1);
}

#[tokio::test]
async fn send_rejects_bad_draft_before_queueing() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(&dir, &mailbox());
    let id = svc.save_draft(Draft::default()).unwrap().id;
    assert!(matches!(
        svc.send(id, 1, false, UNDO_SEND_SECS),
        Err(CoreError::Compose(_))
    ));
    assert_eq!(svc.list_drafts().unwrap().len(), 1);
}

const WITH_ATTACHMENT: &str = "From: Alice <alice@example.com>\r\n\
Reply-To: list@example.com\r\n\
To: user@example.com\r\n\
Subject: Subject 1\r\n\
Message-ID: <orig1@example.com>\r\n\
References: <r0@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Original body\r\n\
--b\r\n\
Content-Type: text/plain; name=\"notes.txt\"\r\n\
Content-Disposition: attachment; filename=\"notes.txt\"\r\n\
\r\n\
attached text\r\n\
--b--\r\n";

#[tokio::test]
async fn forward_without_cached_body_fetches_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_raw(1, WITH_ATTACHMENT.as_bytes().to_vec());
    fake.add(meta(4, 4, 4, Flags::empty(), &["\\Inbox"])); // no raw on the server
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert!(fake.fetch_raw_uids().is_empty());

    let d = svc.new_forward(1, 0).await.unwrap();
    assert_eq!(fake.fetch_raw_uids(), vec![1]);
    assert_eq!(d.kind, DraftKind::Forward);
    assert_eq!(d.subject, "Fwd: Subject 1");
    assert_eq!(d.attachments.len(), 1);
    assert_eq!(d.attachments[0].name, "notes.txt");
    assert_eq!(d.attachments[0].mime, "text/plain");
    assert!(d.html.contains("Original body"));

    assert!(svc.new_forward(4, 0).await.is_err(), "no body, no forward");
}

#[tokio::test]
async fn reply_uses_original_headers() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_raw(1, WITH_ATTACHMENT.as_bytes().to_vec());
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let d = svc.new_reply(1, false, 0).await.unwrap();
    assert_eq!(d.to, ["list@example.com"]);
    assert_eq!(d.in_reply_to.as_deref(), Some("<orig1@example.com>"));
    assert_eq!(
        d.references.as_deref(),
        Some("<r0@example.com> <orig1@example.com>")
    );
    assert!(d.attachments.is_empty());
}

#[tokio::test]
async fn a_stranger_cannot_lead_the_address_suggestions() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeImap::new();
    let mut add = |id: u64, label: &str, from: &str, to: Vec<String>| {
        let mut m = meta(id, id, id as i64, Flags::empty(), &[label]);
        m.from = from.into();
        m.to = to;
        fake.add(m);
    };
    let me = || vec!["user@example.com".to_string()];
    let anna = "Anna Hansen <anna@company.example>";
    add(1, "\\Sent", "user@example.com", vec![anna.into()]);
    add(2, "\\Inbox", anna, me());
    // Many times in one mail, and in many mails.
    let fake_anna = "Anna Hansen <anna@evil.example>".to_string();
    add(
        3,
        "\\Inbox",
        "x@evil.example",
        vec![fake_anna.clone(); 1000],
    );
    for id in 4..20 {
        add(id, "\\Inbox", &fake_anna, me());
    }
    // The name is a real address, but mail would go to the other one.
    add(
        20,
        "\\Inbox",
        "Anna <anna@company.example>, <y@evil.example>",
        me(),
    );
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert_eq!(
        svc.address_suggestions("anna", 10).unwrap(),
        [anna, fake_anna.as_str()]
    );
    assert_eq!(
        svc.address_suggestions("y@", 10).unwrap(),
        ["y@evil.example"]
    );
}

#[tokio::test]
async fn address_suggestions_rank_by_use() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeImap::new();
    let mut add = |id: u64, from: &str, to: &[&str]| {
        let mut m = meta(id, id, id as i64, Flags::empty(), &["\\Inbox"]);
        m.from = from.into();
        m.to = to.iter().map(|s| s.to_string()).collect();
        fake.add(m);
    };
    add(1, "Alice <alice@example.com>", &["user@example.com"]);
    add(2, "ALICE@example.com", &["user@example.com"]);
    add(
        3,
        "user@example.com",
        &["Alice <alice@example.com>", "alex@example.com"],
    );
    add(4, "Bob <bob@example.com>", &["user@example.com"]);
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    assert_eq!(
        svc.address_suggestions("al", 10).unwrap(),
        ["Alice <alice@example.com>", "alex@example.com"]
    );
    assert_eq!(
        svc.address_suggestions("BO", 10).unwrap(),
        ["Bob <bob@example.com>"]
    );
    assert_eq!(svc.address_suggestions("al", 1).unwrap().len(), 1);
    assert!(
        svc.address_suggestions("user", 10).unwrap().is_empty(),
        "not self"
    );
}

#[tokio::test]
async fn attach_files_reads_into_blobs() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(&dir, &mailbox());
    let file = dir.path().join("rapor.pdf");
    std::fs::write(&file, b"%PDF-1.4 hi").unwrap();
    let refs = svc.attach_files(vec![file]).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].name, "rapor.pdf");
    assert_eq!(refs[0].mime, "application/pdf");
    assert_eq!(refs[0].size, 11);
    assert!(
        svc.attach_files(vec![dir.path().join("missing.bin")])
            .is_err()
    );
}

#[tokio::test]
async fn sent_mail_uses_the_name_of_earlier_sent_mail() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = FakeImap::new();
    let mut add = |id: u64, from: &str, label: &str| {
        let mut m = meta(id, id, id as i64, Flags::empty(), &[label]);
        m.from = from.into();
        fake.add(m);
    };
    add(1, "Old Name <user@example.com>", "\\Sent");
    add(2, "Şule User <User@Example.com>", "\\Sent");
    add(3, "user@example.com", "\\Sent"); // as Roligmail sent it before
    add(4, "Alias <alias@example.com>", "\\Sent");
    add(5, "Mallory <user@example.com>", "\\Inbox"); // forged, received
    let smtp = FakeSmtp::new();
    let svc = service(&dir, &fake).with_smtp(Arc::new(smtp.clone()));
    let from = async |t: i64| {
        let id = svc.save_draft(hello()).unwrap().id;
        svc.send(id, 1, false, UNDO_SEND_SECS).unwrap();
        assert_eq!(svc.send_due(t).await.unwrap(), 1);
        let sent = smtp.sent().pop().unwrap();
        assert_eq!(sent.from, "user@example.com", "envelope stays bare");
        let m = mail_parser::MessageParser::default()
            .parse(&sent.raw)
            .unwrap()
            .into_owned();
        let f = m.from().unwrap().first().unwrap();
        assert_eq!(f.address(), Some("user@example.com"));
        f.name().map(str::to_owned)
    };
    assert_eq!(from(now() + 60).await, None, "nothing known yet");
    svc.sync_once().await.unwrap();
    assert_eq!(from(now() + 60).await.as_deref(), Some("Şule User"));
}

const WITH_IMAGES: &str = "From: Alice <alice@example.com>\r\n\
To: user@example.com\r\n\
Subject: Subject 1\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/related; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Hi</p><img src=\"cid:logo%2B1@x\"><img src=\"CID:two@x\"><script>x()</script>\r\n\
--b\r\n\
Content-Type: image/png; name=\"logo.png\"\r\n\
Content-ID: <logo+1@x>\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\
\r\n\
one\r\n\
--b\r\n\
Content-Type: image/png; name=\"two.png\"\r\n\
Content-ID: <two@x>\r\n\
Content-Disposition: attachment; filename=\"two.png\"\r\n\
\r\n\
two\r\n\
--b\r\n\
Content-Type: image/png; name=\"unused.png\"\r\n\
Content-ID: <unused@x>\r\n\
Content-Disposition: inline; filename=\"unused.png\"\r\n\
\r\n\
three\r\n\
--b--\r\n";

#[tokio::test]
async fn a_forward_lists_a_file_that_poses_as_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    let raw = WITH_IMAGES.replacen("image/png", "application/x-sh", 1);
    fake.set_raw(1, raw.into_bytes());
    let svc = service(&dir, &fake);
    svc.sync_once().await.unwrap();
    let d = svc.new_forward(1, 0).await.unwrap();
    let ids: Vec<_> = d.attachments.iter().map(|a| &a.content_id).collect();
    assert_eq!(ids, [&None, &Some("two@x".into()), &None]);
}

#[tokio::test]
async fn forward_keeps_cid_images() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    fake.set_raw(1, WITH_IMAGES.as_bytes().to_vec());
    let smtp = FakeSmtp::new();
    let svc = service(&dir, &fake).with_smtp(Arc::new(smtp.clone()));
    svc.sync_once().await.unwrap();

    let mut d = svc.new_forward(1, 0).await.unwrap();
    assert!(d.html.contains("cid:logo%2B1@x"), "{}", d.html);
    assert!(!d.html.contains("script"));
    let cids: Vec<_> = d
        .attachments
        .iter()
        .map(|a| (a.name.as_str(), a.content_id.as_deref()))
        .collect();
    assert_eq!(
        cids,
        [
            ("logo.png", Some("logo+1@x")),
            ("two.png", Some("two@x")),
            ("unused.png", None),
        ]
    );

    d.to = vec!["bob@example.com".into()];
    let id = svc.save_draft(d).unwrap().id;
    svc.send(id, 1, false, UNDO_SEND_SECS).unwrap();
    assert_eq!(svc.send_due(now() + 60).await.unwrap(), 1);
    let out = roligmail_core::mime::parse(&smtp.sent()[0].raw);
    assert!(out.html.unwrap().contains("cid:logo%2B1@x"));
    let ids: Vec<_> = out.parts.iter().map(|p| p.content_id.as_deref()).collect();
    assert_eq!(ids, [Some("logo+1@x"), Some("two@x"), None]);

    let reply = svc.new_reply(1, false, 0).await.unwrap();
    assert!(!reply.html.contains("cid:"), "a reply has no parts to show");
}
