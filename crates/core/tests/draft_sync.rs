//! Drafts and Gmail against the fake server. The first concern is that no
//! text is lost: conflicts, cut-off uploads and sends of a changed draft.

mod common;

use common::{Fixture, fixture};
use roligmail_core::CoreError;
use roligmail_core::blobs::BlobStore;
use roligmail_core::compose::import::{digest, import};
use roligmail_core::compose::mime::{ComposeError, build, build_draft};
use roligmail_core::compose::{AttachmentRef, Draft, DraftId};
use roligmail_core::events::{CoreEvent, EventBus};
use roligmail_core::gmail::SpecialUse;
use roligmail_core::outbox::send_due;
use roligmail_core::store::{OutboxId, RemoteDraft};
use roligmail_core::sync::{drafts, incremental, initial};
use roligmail_core::testing::{FakeImap, FakeSmtp};

const ME: &str = "user@example.com";
/// Later than any upload pause or retry in these tests.
const LATER: i64 = 4_000_000_000;

struct Env {
    f: Fixture,
    blobs: BlobStore,
    imap: FakeImap,
    smtp: FakeSmtp,
}

fn text(subject: &str, body: &str) -> Draft {
    Draft {
        to: vec!["alice@example.com".into()],
        subject: subject.into(),
        html: format!("<p>{body}</p>"),
        ..Default::default()
    }
}

async fn env() -> Env {
    let f = fixture();
    let blobs = BlobStore::new(f.dir.path().join("blobs"));
    let mut e = Env {
        f,
        blobs,
        imap: FakeImap::new(),
        smtp: FakeSmtp::new(),
    };
    initial::run(&mut e.imap, &mut e.f.store, e.f.acct, 1000)
        .await
        .unwrap();
    e
}

impl Env {
    fn raw(&self, d: &Draft) -> Vec<u8> {
        build_draft(d, ME, &self.blobs, 0).unwrap().raw
    }

    fn save(&mut self, d: &Draft) -> DraftId {
        self.f.store.save_draft(self.f.acct, d).unwrap().id
    }

    fn get(&self, id: DraftId) -> Option<Draft> {
        self.f.store.get_draft(self.f.acct, id).unwrap()
    }

    /// Changes the body of a saved draft, as its panel does.
    fn edit(&mut self, id: DraftId, body: &str) {
        let d = Draft {
            html: format!("<p>{body}</p>"),
            ..self.get(id).unwrap()
        };
        assert_eq!(self.save(&d), id);
    }

    fn discard(&mut self, id: DraftId) {
        let rev = self.get(id).unwrap().rev;
        self.f.store.delete_draft(self.f.acct, id, rev).unwrap();
    }

    /// The draft steps of one sync pass.
    async fn try_sync(&mut self) -> roligmail_core::Result<()> {
        let (imap, st, acct) = (&mut self.imap, &mut self.f.store, self.f.acct);
        drafts::recover(imap, st, &self.blobs, acct, ME).await?;
        incremental::shallow(imap, st, acct).await?;
        while drafts::pull(imap, st, &self.blobs, acct, ME, LATER)
            .await?
            .more
        {}
        drafts::push(imap, st, &self.blobs, acct, ME, LATER).await?;
        drafts::empty_trash_list(imap, st, acct, LATER).await
    }

    async fn sync(&mut self) {
        self.try_sync().await.unwrap();
    }

    fn bodies(&self) -> Vec<String> {
        let mut v: Vec<_> = self
            .f
            .store
            .list_drafts(self.f.acct)
            .unwrap()
            .into_iter()
            .map(|d| d.html)
            .collect();
        v.sort();
        v
    }

    fn remote_bodies(&self) -> Vec<String> {
        let mut v: Vec<_> = self
            .imap
            .drafts()
            .iter()
            .map(|(_, raw)| import(raw, &self.blobs, ME).unwrap().unwrap().html)
            .collect();
        v.sort();
        v
    }

    /// Commands that changed the mailbox.
    fn writes(&self) -> usize {
        self.imap
            .write_calls()
            .iter()
            .filter(|c| !c.starts_with("SEARCH"))
            .count()
    }

    fn queue(&mut self, id: DraftId) -> OutboxId {
        let d = self.get(id).unwrap();
        let built = build(&d, ME, &self.blobs, 0).unwrap();
        let blob = self.blobs.put(&built.raw).unwrap();
        let key = built.message_id.trim_matches(['<', '>']).to_owned();
        self.imap
            .set_search_result(&format!("rfc822msgid:{key}"), &[]);
        self.f
            .store
            .enqueue_send(self.f.acct, id, d.rev, &built, &blob, 0)
            .unwrap()
    }

    async fn send(&mut self) -> Vec<CoreEvent> {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        send_due(
            &mut self.imap,
            &self.smtp,
            &mut self.f.store,
            &self.blobs,
            self.f.acct,
            ME,
            &bus,
            LATER,
        )
        .await
        .unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }
}

// ---- Upload ----

#[tokio::test(start_paused = true)]
async fn upload_then_replace_moves_old_copy_to_trash() {
    let mut e = env().await;
    let id = e.save(&text("Plan", "one"));
    e.sync().await;
    let first = e.imap.drafts();
    assert_eq!(first.len(), 1);
    let st = e.f.store.draft_sync(e.f.acct, id).unwrap();
    assert!(st.in_gmail && st.synced && st.error.is_none());

    e.edit(id, "two");
    assert!(!e.f.store.draft_sync(e.f.acct, id).unwrap().synced);
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>two</p>"]);
    assert_eq!(e.imap.msgids_in(SpecialUse::Trash), [first[0].0]);

    // Later passes change nothing and do not bring the old copy back.
    let writes = e.writes();
    e.sync().await;
    e.sync().await;
    assert_eq!(e.writes(), writes);
    assert_eq!(e.bodies(), ["<p>two</p>"]);
}

#[tokio::test(start_paused = true)]
async fn upload_waits_for_a_pause_and_big_drafts_for_the_close() {
    let mut e = env().await;
    let (acct, mut d) = (e.f.acct, text("s", "x"));
    d.updated_at = 100;
    let id = e.save(&d);
    assert!(e.f.store.due_uploads(acct, 109).unwrap().is_empty());
    assert_eq!(e.f.store.due_uploads(acct, 110).unwrap(), [id]);
    assert_eq!(e.f.store.next_draft_sync_at(acct).unwrap(), Some(110));

    let mut big = text("big", "x");
    big.attachments = vec![AttachmentRef {
        blob: e.blobs.put(b"x").unwrap(),
        name: "a.bin".into(),
        mime: "application/octet-stream".into(),
        size: 6 * 1024 * 1024,
        content_id: None,
    }];
    let big = e.save(&big);
    assert_eq!(e.f.store.due_uploads(acct, LATER).unwrap(), [id]);
    e.f.store.upload_draft_now(acct, big, 50).unwrap();
    assert_eq!(e.f.store.due_uploads(acct, 50).unwrap(), [big]);
}

#[tokio::test(start_paused = true)]
async fn lost_append_answer_makes_no_second_copy() {
    let mut e = env().await;
    let id = e.save(&text("s", "typed"));
    e.imap.lose_append_answer();
    assert!(e.try_sync().await.is_err());
    assert_eq!(e.imap.drafts().len(), 1);
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>typed</p>"]);
    assert_eq!(e.bodies(), ["<p>typed</p>"]);
    assert!(e.f.store.draft_sync(e.f.acct, id).unwrap().synced);
}

#[tokio::test(start_paused = true)]
async fn upload_that_never_arrived_goes_again() {
    let mut e = env().await;
    e.save(&text("s", "typed"));
    e.imap
        .fail_command("APPEND", CoreError::Imap("connection lost".into()));
    assert!(e.try_sync().await.is_err());
    assert!(e.imap.drafts().is_empty());
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>typed</p>"]);
}

#[tokio::test(start_paused = true)]
async fn copy_that_shows_up_late_is_no_second_draft() {
    let mut e = env().await;
    e.save(&text("s", "typed"));
    e.imap
        .fail_command("APPEND", CoreError::Imap("connection lost".into()));
    assert!(e.try_sync().await.is_err());
    let mid = e.f.store.pending_uploads(e.f.acct).unwrap()[0]
        .message_id
        .clone();
    e.sync().await; // looked for, given up, uploaded again
    let late = format!("Message-ID: <{mid}>\r\nSubject: s\r\n\r\ntyped\r\n");
    e.imap.add_draft(late.as_bytes());
    e.sync().await;
    let (imap, st, acct) = (&mut e.imap, &mut e.f.store, e.f.acct);
    drafts::empty_trash_list(imap, st, acct, LATER + 60)
        .await
        .unwrap();
    assert_eq!(e.bodies(), ["<p>typed</p>"]);
    assert_eq!(e.imap.drafts().len(), 1);
    assert_eq!(e.imap.msgids_in(SpecialUse::Trash).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn edit_during_a_cut_off_upload_is_uploaded_too() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.imap.lose_append_answer();
    assert!(e.try_sync().await.is_err());
    e.edit(id, "two");
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>two</p>"]);
    assert_eq!(e.remote_bodies(), ["<p>two</p>"]);
    assert_eq!(e.imap.msgids_in(SpecialUse::Trash).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn discard_during_a_cut_off_upload_leaves_nothing_in_drafts() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.imap.lose_append_answer();
    assert!(e.try_sync().await.is_err());
    e.discard(id);
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
    assert_eq!(e.imap.msgids_in(SpecialUse::Trash).len(), 1);
    assert!(e.bodies().is_empty(), "not imported again");
}

#[tokio::test(start_paused = true)]
async fn refused_upload_shows_the_reason_and_waits_for_an_edit() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.imap
        .fail_command("APPEND", CoreError::Rejected("over quota".into()));
    e.sync().await;
    let st = e.f.store.draft_sync(e.f.acct, id).unwrap();
    assert_eq!(st.error.as_deref(), Some("over quota"));
    e.sync().await;
    assert!(e.imap.drafts().is_empty(), "no retry without an edit");
    e.edit(id, "two");
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>two</p>"]);
}

#[tokio::test(start_paused = true)]
async fn draft_with_a_lost_file_does_not_stop_the_others() {
    let mut e = env().await;
    let mut broken = text("broken", "x");
    broken.attachments = vec![AttachmentRef {
        blob: roligmail_core::blobs::BlobHash("ab".repeat(32)),
        name: "a".into(),
        mime: "text/plain".into(),
        size: 1,
        content_id: None,
    }];
    let id = e.save(&broken);
    e.save(&text("fine", "fine"));
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>fine</p>"]);
    let st = e.f.store.draft_sync(e.f.acct, id).unwrap();
    assert!(st.error.is_some());
}

// ---- Changes made in Gmail ----

#[tokio::test(start_paused = true)]
async fn draft_written_in_gmail_is_imported() {
    let mut e = env().await;
    let msgid = e.imap.add_draft(&e.raw(&text("Phone", "from the phone")));
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>from the phone</p>"]);
    let id =
        e.f.store
            .draft_of_message(e.f.acct, msgid)
            .unwrap()
            .unwrap();
    assert_eq!(e.get(id).unwrap().subject, "Phone");
    assert_eq!(e.writes(), 0, "nothing to upload");
    e.sync().await;
    assert_eq!(e.bodies().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn gmail_edit_replaces_a_clean_draft_in_place() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    let rev = e.get(id).unwrap().rev;
    let raw = e.raw(&text("s", "one, more on the phone"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    let writes = e.writes();
    e.sync().await;
    let d = e.get(id).unwrap();
    assert_eq!(d.html, "<p>one, more on the phone</p>");
    assert!(d.rev > rev, "an open panel sees that its copy is old");
    assert_eq!(e.bodies().len(), 1);
    assert_eq!(e.writes(), writes, "nothing to upload");
}

#[tokio::test(start_paused = true)]
async fn edits_on_both_sides_keep_both() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.edit(id, "mac");
    let raw = e.raw(&text("s", "phone"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.sync().await;
    e.sync().await;
    assert_eq!(e.get(id).unwrap().html, "<p>mac</p>");
    assert_eq!(e.bodies(), ["<p>mac</p>", "<p>phone</p>"]);
    assert_eq!(e.remote_bodies(), ["<p>mac</p>", "<p>phone</p>"]);
}

#[tokio::test(start_paused = true)]
async fn open_panel_does_not_overwrite_a_gmail_edit() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    let panel = e.get(id).unwrap();
    let raw = e.raw(&text("s", "phone"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.sync().await;
    // The panel did not reload before the user typed.
    let saved = e.save(&Draft {
        html: "<p>mac</p>".into(),
        ..panel
    });
    assert_ne!(saved, id);
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>mac</p>", "<p>phone</p>"]);
    assert_eq!(e.remote_bodies(), ["<p>mac</p>", "<p>phone</p>"]);
}

#[tokio::test(start_paused = true)]
async fn draft_deleted_in_gmail_goes_here_unless_edited() {
    let mut e = env().await;
    let clean = e.save(&text("clean", "clean"));
    let dirty = e.save(&text("dirty", "one"));
    e.sync().await;
    e.edit(dirty, "two");
    for (msgid, _) in e.imap.drafts() {
        e.imap.remove_draft(msgid);
    }
    e.sync().await;
    assert!(e.get(clean).is_none());
    assert_eq!(e.bodies(), ["<p>two</p>"]);
    assert_eq!(e.remote_bodies(), ["<p>two</p>"], "uploaded as a new draft");

    // It may have been sent there, so it does not go out unasked: not now,
    // and not after another edit.
    assert!(e.get(dirty).unwrap().removed);
    e.edit(dirty, "three");
    e.sync().await;
    let d = e.get(dirty).unwrap();
    assert!(d.removed);
    let built = build(&d, ME, &e.blobs, 0).unwrap();
    let raw = e.blobs.put(&built.raw).unwrap();
    let (st, acct) = (&mut e.f.store, e.f.acct);
    let refused = st.enqueue_send(acct, dirty, d.rev, &built, &raw, 0);
    assert!(matches!(
        refused,
        Err(CoreError::Compose(ComposeError::Removed))
    ));
    st.allow_send(acct, dirty).unwrap();
    st.enqueue_send(acct, dirty, d.rev, &built, &raw, 0)
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn text_of_a_draft_that_is_gone_is_saved_with_the_warning() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    let open = e.get(id).unwrap(); // in a panel
    for (msgid, _) in e.imap.drafts() {
        e.imap.remove_draft(msgid);
    }
    e.sync().await;
    assert!(e.get(id).is_none());
    let saved = e.save(&Draft {
        html: "<p>typed on</p>".into(),
        ..open
    });
    assert_ne!(saved, id);
    assert!(e.get(saved).unwrap().removed);
}

#[tokio::test(start_paused = true)]
async fn only_the_revision_on_screen_can_be_discarded() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.edit(id, "two");
    let st = &mut e.f.store;
    assert!(matches!(
        st.delete_draft(e.f.acct, id, 1),
        Err(CoreError::Compose(ComposeError::Changed))
    ));
    assert!(e.get(id).is_some());
    e.discard(id);
    assert!(e.get(id).is_none());
}

#[tokio::test(start_paused = true)]
async fn stale_local_list_does_not_delete_a_draft() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    // No sync of All Mail since the upload: the list does not have it yet.
    let (imap, st) = (&mut e.imap, &mut e.f.store);
    let pulled = drafts::pull(imap, st, &e.blobs, e.f.acct, ME, LATER)
        .await
        .unwrap();
    assert!(!pulled.changed);
    assert!(e.get(id).is_some());
}

/// Recorded in spike S9: Gmail web saves a draft again when it is only
/// opened, with other HTML.
const OURS: &str = "<p>Typed text, revision 2.</p><p><img src=\"cid:img1@roligmail.test\"></p>\
    <!--rsmail-quote--><p>On Monday, a test wrote:</p><blockquote class=\"gmail_quote\" \
    style=\"margin:0 0 0 .8ex\"><table><tr><td style=\"color:#c00\">Quoted cell</td></tr>\
    </table></blockquote>";
const WEB: &str = "<div dir=\"ltr\"><p>Typed text, revision 2.</p><p>\
    <img src=\"cid:img1@roligmail.test\" data-surl=\"cid:img1@roligmail.test\"></p>\
    <p>On Monday, a test wrote:</p><blockquote class=\"gmail_quote\" \
    style=\"margin:0 0 0 .8ex\"><table><tbody><tr><td style=\"color:#c00\">Quoted cell</td>\
    </tr></tbody></table></blockquote></div>";

fn with_image(e: &Env, html: &str) -> Draft {
    Draft {
        html: html.into(),
        attachments: vec![AttachmentRef {
            blob: e.blobs.put(b"\x89PNG fake").unwrap(),
            name: "img1.png".into(),
            mime: "image/png".into(),
            size: 9,
            content_id: Some("img1@roligmail.test".into()),
        }],
        ..text("Rewrite", "")
    }
}

#[tokio::test(start_paused = true)]
async fn draft_only_opened_in_gmail_web_is_no_edit() {
    let mut e = env().await;
    let id = e.save(&with_image(&e, OURS));
    e.sync().await;
    let before = e.get(id).unwrap();
    let raw = e.raw(&with_image(&e, WEB));
    let msgid = e.imap.drafts()[0].0;
    let new = e.imap.edit_draft(msgid, &raw);
    e.sync().await;
    assert_eq!(e.get(id).unwrap(), before, "our HTML and quote stay");
    assert_eq!(e.f.store.draft_of_message(e.f.acct, new).unwrap(), Some(id));
    // An edit after that replaces Gmail's copy.
    e.edit(id, "next");
    e.sync().await;
    assert_eq!(e.remote_bodies(), ["<p>next</p>"]);
}

// ---- Send ----

#[tokio::test(start_paused = true)]
async fn send_moves_the_gmail_draft_to_trash() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.queue(id);
    let events = e.send().await;
    assert!(events.contains(&CoreEvent::Sent { draft_id: id.0 }));
    assert_eq!(e.smtp.sent().len(), 1);
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
    assert!(e.bodies().is_empty(), "the old copy is not imported");
}

#[tokio::test(start_paused = true)]
async fn draft_sent_or_deleted_on_the_phone_is_not_sent_again() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.queue(id);
    let msgid = e.imap.drafts()[0].0;
    e.imap.remove_draft(msgid);
    let events = e.send().await;
    assert!(
        matches!(&events[..], [CoreEvent::SendFailed { draft_id, .. }] if *draft_id == id.0),
        "{events:?}"
    );
    assert!(e.smtp.sent().is_empty());
    assert_eq!(e.bodies(), ["<p>one</p>"], "the text stays");
}

#[tokio::test(start_paused = true)]
async fn draft_changed_on_the_phone_stops_the_send_and_keeps_both() {
    let mut e = env().await;
    let id = e.save(&text("s", "mac"));
    e.sync().await;
    e.queue(id);
    let raw = e.raw(&text("s", "phone"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.send().await;
    assert!(e.smtp.sent().is_empty());
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>mac</p>", "<p>phone</p>"]);
}

#[tokio::test(start_paused = true)]
async fn pull_leaves_a_draft_being_sent_alone() {
    let mut e = env().await;
    let id = e.save(&text("s", "mac"));
    e.sync().await;
    e.queue(id);
    let raw = e.raw(&text("s", "phone"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.sync().await;
    assert_eq!(e.get(id).unwrap().html, "<p>mac</p>");
    e.send().await;
    assert!(e.smtp.sent().is_empty(), "the change is still noticed");
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>mac</p>", "<p>phone</p>"]);
}

#[tokio::test(start_paused = true)]
async fn draft_only_opened_in_gmail_web_is_still_sent() {
    let mut e = env().await;
    let id = e.save(&with_image(&e, OURS));
    e.sync().await;
    e.queue(id);
    let raw = e.raw(&with_image(&e, WEB));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.send().await;
    assert_eq!(e.smtp.sent().len(), 1);
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn local_edit_after_the_upload_is_what_gets_sent() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.edit(id, "two");
    e.queue(id);
    e.send().await;
    let sent = e.smtp.sent();
    assert!(String::from_utf8_lossy(&sent[0].raw).contains("two"));
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
}

/// The user pressed Send while a pull was already looking at the draft.
#[tokio::test(start_paused = true)]
async fn pull_that_overlaps_a_send_does_not_hide_the_change() {
    let mut e = env().await;
    let acct = e.f.acct;
    let gone = e.save(&text("s", "gone"));
    let edited = e.save(&text("s", "mac"));
    e.sync().await;
    let msgid = |e: &Env, id| {
        let linked = e.f.store.linked_drafts(acct).unwrap();
        linked.into_iter().find(|l| l.id == id).unwrap().remote
    };
    e.queue(gone);
    e.queue(edited);
    let (a, b) = (msgid(&e, gone), msgid(&e, edited));
    e.imap.remove_draft(a.gm_msgid);
    let phone = text("s", "phone");
    let raw = e.raw(&phone);
    let new = RemoteDraft {
        gm_msgid: e.imap.edit_draft(b.gm_msgid, &raw),
        digest: digest(&phone),
        ..b
    };
    // What the pull decided before the sends were queued.
    e.f.store.drop_remote_draft(gone, LATER).unwrap();
    e.f.store
        .take_remote_edit(acct, edited, &phone, &new, LATER)
        .unwrap();
    e.send().await;
    assert!(e.smtp.sent().is_empty());
    e.sync().await;
    assert_eq!(e.bodies(), ["<p>gone</p>", "<p>mac</p>", "<p>phone</p>"]);
}

/// A crash between the check and its result must not lose the finding.
#[tokio::test(start_paused = true)]
async fn check_before_a_send_can_be_repeated() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.queue(id);
    let msgid = e.imap.drafts()[0].0;
    e.imap.remove_draft(msgid);
    let (imap, st, acct) = (&mut e.imap, &mut e.f.store, e.f.acct);
    for _ in 0..2 {
        assert!(
            !drafts::may_send(imap, st, &e.blobs, acct, id, ME)
                .await
                .unwrap()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_revision_on_screen_can_be_queued() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    let seen = e.get(id).unwrap();
    e.edit(id, "two");
    let built = build(&seen, ME, &e.blobs, 0).unwrap();
    let blob = e.blobs.put(&built.raw).unwrap();
    let acct = e.f.acct;
    let refused = e.f.store.enqueue_send(acct, id, seen.rev, &built, &blob, 0);
    assert!(matches!(
        refused,
        Err(CoreError::Compose(ComposeError::Changed))
    ));
}

// ---- Discard ----

#[tokio::test(start_paused = true)]
async fn discarded_draft_that_gmail_saved_again_stays_gone() {
    let mut e = env().await;
    let id = e.save(&with_image(&e, OURS));
    e.sync().await;
    let raw = e.raw(&with_image(&e, WEB));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.discard(id);
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
    assert!(e.bodies().is_empty());
}

/// Gmail saved it again after the pull, before the copy was removed.
#[tokio::test(start_paused = true)]
async fn copy_saved_again_during_a_pass_stays_gone() {
    let mut e = env().await;
    let id = e.save(&with_image(&e, OURS));
    e.sync().await;
    let raw = e.raw(&with_image(&e, WEB));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.discard(id);
    let (imap, st, acct) = (&mut e.imap, &mut e.f.store, e.f.acct);
    drafts::empty_trash_list(imap, st, acct, LATER - 60)
        .await
        .unwrap();
    e.sync().await;
    assert!(e.imap.drafts().is_empty());
    assert!(e.bodies().is_empty());
    // And the list does empty itself.
    assert_eq!(e.f.store.next_draft_sync_at(e.f.acct).unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn discarded_draft_that_was_edited_in_gmail_comes_back() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    let raw = e.raw(&text("s", "one and more"));
    let msgid = e.imap.drafts()[0].0;
    e.imap.edit_draft(msgid, &raw);
    e.discard(id);
    e.sync().await;
    assert_eq!(
        e.bodies(),
        ["<p>one and more</p>"],
        "nobody discarded this text"
    );
}

#[tokio::test(start_paused = true)]
async fn discard_moves_the_gmail_copy_to_trash() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    e.discard(id);
    e.imap.fail_command("MOVE", CoreError::Throttled);
    e.sync().await;
    assert_eq!(e.imap.drafts().len(), 1);
    assert!(e.bodies().is_empty(), "not imported while it waits");
    let acct = e.f.acct;
    let next = e.f.store.next_draft_sync_at(acct).unwrap().unwrap();
    drafts::empty_trash_list(&mut e.imap, &mut e.f.store, acct, next)
        .await
        .unwrap();
    assert!(e.imap.drafts().is_empty());
    assert_eq!(e.imap.msgids_in(SpecialUse::Trash).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn message_that_is_no_draft_any_more_is_not_removed() {
    let mut e = env().await;
    let id = e.save(&text("s", "one"));
    e.sync().await;
    let uid = e.imap.drafts().len() as u32;
    e.discard(id);
    // Sent from the phone: same message, no `\Draft`.
    e.imap.set_labels(uid, &["\\Sent"]);
    e.sync().await;
    assert!(e.imap.msgids_in(SpecialUse::Trash).is_empty());
}

// ---- Import ----

#[tokio::test(start_paused = true)]
async fn draft_survives_the_round_trip() {
    let e = env().await;
    let d = Draft {
        to: vec!["Şükrü Ölmez <sukru@example.com>".into()],
        cc: vec!["cem@example.com".into()],
        bcc: vec!["gizli@example.com".into()],
        in_reply_to: Some("<a@x>".into()),
        references: Some("<r@x> <a@x>".into()),
        ..with_image(&e, OURS)
    };
    let back = import(&e.raw(&d), &e.blobs, ME).unwrap().unwrap();
    assert_eq!((&back.to, &back.cc, &back.bcc), (&d.to, &d.cc, &d.bcc));
    assert_eq!(back.subject, d.subject);
    assert_eq!(back.in_reply_to, d.in_reply_to);
    assert_eq!(back.references, d.references);
    assert_eq!(back.attachments, d.attachments);
    assert!(back.html.contains("<!--rsmail-quote--><p>On Monday"));
    assert!(back.html.contains("color:#c00"), "quote styles stay");
    assert_eq!(digest(&back), digest(&d));
}

#[tokio::test(start_paused = true)]
async fn incomplete_drafts_can_be_uploaded_and_read() {
    let e = env().await;
    let d = Draft {
        to: vec!["ali".into(), "bob@example.com".into()],
        ..Default::default()
    };
    let back = import(&e.raw(&d), &e.blobs, ME).unwrap().unwrap();
    assert_eq!(back.to, ["bob@example.com"]);
    import(&e.raw(&Draft::default()), &e.blobs, ME)
        .unwrap()
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn import_reads_plain_text_and_drops_scripts() {
    let e = env().await;
    let plain = import(b"Subject: x\r\n\r\na < b\r\n\r\nc\r\n", &e.blobs, ME)
        .unwrap()
        .unwrap();
    assert_eq!(plain.html, "<p>a &lt; b</p><p></p><p>c</p>");
    let raw = b"Subject: x\r\nContent-Type: text/html\r\n\r\n\
        <p onclick=\"x()\">hi</p><script>alert(1)</script>\
        <div class=\"gmail_quote\"><p>old</p></div>";
    let html = import(raw, &e.blobs, ME).unwrap().unwrap().html;
    assert_eq!(
        html,
        "<p>hi</p><!--rsmail-quote--><div class=\"gmail_quote\"><p>old</p></div>"
    );
}

#[tokio::test(start_paused = true)]
async fn draft_from_another_own_address_keeps_it() {
    let mut e = env().await;
    let alias = "Work <work@example.com>";
    let raw = build_draft(&text("s", "one"), alias, &e.blobs, 0)
        .unwrap()
        .raw;
    e.imap.add_draft(&raw);
    e.sync().await;
    let id = e.f.store.list_drafts(e.f.acct).unwrap()[0].id.unwrap();
    assert_eq!(e.get(id).unwrap().from.as_deref(), Some(alias));
    e.edit(id, "two");
    e.sync().await;
    let copy = import(&e.imap.drafts()[0].1, &e.blobs, ME)
        .unwrap()
        .unwrap();
    assert_eq!(copy.from.as_deref(), Some(alias));
    let sent = build(&copy, ME, &e.blobs, 0).unwrap();
    assert!(String::from_utf8_lossy(&sent.raw).contains("work@example.com"));
    // Only the sender changed: that is another draft.
    let own = Draft {
        from: None,
        ..copy.clone()
    };
    assert_ne!(digest(&own), digest(&copy));
}

/// The upload is looked up by its Message-ID, and IMAP takes only ASCII there.
#[tokio::test(start_paused = true)]
async fn draft_from_a_non_ascii_domain_does_not_stop_the_sync() {
    let mut e = env().await;
    for from in ["Ben <ben@şirket.com.tr>", "Ben <ben@a\"b.example>"] {
        let id = e.save(&Draft {
            from: Some(from.into()),
            ..text("s", "one")
        });
        e.sync().await;
        assert!(e.f.store.draft_sync(e.f.acct, id).unwrap().synced, "{from}");
    }
}

#[tokio::test(start_paused = true)]
async fn answer_around_the_quote_stays_editable() {
    let e = env().await;
    let html = |body: &str| {
        let raw = format!("Subject: x\r\nContent-Type: text/html\r\n\r\n{body}");
        import(raw.as_bytes(), &e.blobs, ME).unwrap().unwrap().html
    };
    let quote = "<blockquote class=\"gmail_quote\"><div>q</div></blockquote>";
    for answered in [
        format!("<div>top{quote}below</div>"),
        format!(
            "<div class=\"gmail_quote\"><div>On Monday, A wrote:</div>{quote}between{quote}</div>"
        ),
    ] {
        assert!(!html(&answered).contains("rsmail-quote"), "{answered}");
        // Also if the other client kept our mark.
        let marked = format!("<!--rsmail-quote-->{answered}");
        assert!(!html(&marked).contains("rsmail-quote"), "{marked}");
    }
    for plain in [
        format!("<div>top{quote}<br>&nbsp;</div>"),
        format!("top<div class=\"gmail_quote\"><div>On Monday, A wrote:</div>{quote}</div><br>"),
        // A forwarded mail can hold quotes and text of its own.
        format!(
            "top<div class=\"gmail_quote\"><div>---------- Forwarded message</div>{quote}text</div>"
        ),
    ] {
        assert!(html(&plain).contains("rsmail-quote"), "{plain}");
    }
}

#[test]
fn digest_sees_every_kind_of_edit() {
    let d = text("s", "body");
    let base = digest(&d);
    let mut other = d.clone();
    other.bcc = vec!["x@example.com".into()];
    let mut file = d.clone();
    file.attachments = vec![AttachmentRef {
        blob: roligmail_core::blobs::BlobHash("ab".repeat(32)),
        name: "a".into(),
        mime: "text/plain".into(),
        size: 1,
        content_id: None,
    }];
    for changed in [text("t", "body"), text("s", "bodx"), other, file] {
        assert_ne!(digest(&changed), base);
    }
    let named = Draft {
        to: vec!["Alice <ALICE@example.com>".into()],
        ..d
    };
    assert_eq!(digest(&named), base, "only the address counts");
}

/// Gmail may write the user's address with its own dots.
#[tokio::test(start_paused = true)]
async fn a_draft_from_another_spelling_of_my_address_is_mine() {
    let e = env().await;
    let read = |from: &str| {
        let raw = format!("From: {from}\r\nTo: a@b.no\r\nSubject: x\r\n\r\nhi\r\n");
        import(raw.as_bytes(), &e.blobs, "firstlast@gmail.com")
            .unwrap()
            .unwrap()
    };
    let (a, b) = (read("firstlast@gmail.com"), read("first.last@gmail.com"));
    assert_eq!((&a.from, &b.from), (&None, &None));
    assert_eq!(digest(&a), digest(&b));
    assert!(read("alias@example.com").from.is_some());
}

#[tokio::test]
async fn gmail_never_keeps_a_draft_that_will_be_encrypted() {
    let mut e = env().await;
    let secret = Draft {
        encrypt: true,
        ..text("s", "secret")
    };
    let id = e.save(&secret);
    e.sync().await;
    assert!(e.remote_bodies().is_empty());

    let open = Draft {
        encrypt: false,
        ..e.get(id).unwrap()
    };
    assert_eq!(e.save(&open), id);
    e.sync().await;
    assert_eq!(e.remote_bodies().len(), 1);

    // The user changes their mind: the copy goes to Trash, the draft stays.
    let secret = Draft {
        encrypt: true,
        ..e.get(id).unwrap()
    };
    assert_eq!(e.save(&secret), id);
    e.sync().await;
    assert!(e.remote_bodies().is_empty());
    assert!(e.get(id).unwrap().encrypt);
}
