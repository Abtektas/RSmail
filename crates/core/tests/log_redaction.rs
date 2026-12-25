//! No text of a mail, address or error text may reach the log.

mod common;

use common::meta;
use roligmail_core::compose::{Draft, DraftKind};
use roligmail_core::service::{MailService, UNDO_SEND_SECS};
use roligmail_core::smtp::SmtpError;
use roligmail_core::store::{Action, Flags, Scope};
use roligmail_core::testing::{FakeImap, FakeSmtp};
use roligmail_core::{AuthError, CoreError};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::level_filters::LevelFilter;

/// Part of every text that must stay out.
const MARK: &str = "zqmarker";
const ME: &str = "me-zqmarker@example.com";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Takes every line of every crate on this thread, more than the app's
    /// file does.
    fn start() -> (Log, tracing::subscriber::DefaultGuard) {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(LevelFilter::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    /// The log has no marker. It has each of `lines`, so the test did see
    /// what it is about.
    #[track_caller]
    fn check(&self, lines: &[&str]) {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        assert!(!text.to_lowercase().contains(MARK), "marker in:\n{text}");
        for line in lines {
            assert!(text.contains(line), "no {line:?} in:\n{text}");
        }
    }
}

fn mailbox() -> FakeImap {
    let mut fake = FakeImap::new();
    add_mail(&mut fake, 1..=3);
    fake
}

fn add_mail(fake: &mut FakeImap, ids: std::ops::RangeInclusive<u64>) {
    for i in ids {
        let label = format!("Label {MARK}");
        let mut m = meta(i, i, i as i64, Flags::empty(), &["\\Inbox", &label]);
        m.subject = format!("Subject {MARK}");
        m.from = format!("Anna {MARK} <anna-{MARK}@example.com>");
        m.to = vec![ME.into()];
        m.message_id = Some(format!("<{i}-{MARK}@example.com>"));
        fake.add(m);
        fake.set_raw(
            i as u32,
            format!(
                "From: anna-{MARK}@example.com\r\nTo: {ME}\r\nSubject: Subject {MARK}\r\n\
                 MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
                 --b\r\nContent-Type: text/plain\r\n\r\nBody {MARK} https://{MARK}.example.com/\r\n\
                 --b\r\nContent-Type: application/pdf\r\n\
                 Content-Disposition: attachment; filename=\"{MARK}.pdf\"\r\n\r\nx\r\n--b--\r\n"
            )
            .into_bytes(),
        );
    }
}

/// A service whose connects fail with `error` while `offline` is set.
fn service(
    dir: &tempfile::TempDir,
    fake: &FakeImap,
    smtp: &FakeSmtp,
    offline: &Arc<AtomicBool>,
    error: fn() -> CoreError,
) -> MailService<FakeImap> {
    let (fake, offline) = (fake.clone(), offline.clone());
    MailService::with_connector(dir.path(), ME, move || {
        let (conn, offline) = (fake.clone(), offline.load(Ordering::SeqCst));
        async move { if offline { Err(error()) } else { Ok(conn) } }
    })
    .unwrap()
    .with_smtp(Arc::new(smtp.clone()))
}

fn draft(svc: &MailService<FakeImap>, dir: &tempfile::TempDir) -> Draft {
    let file = dir.path().join(format!("{MARK}.txt"));
    std::fs::write(&file, "attached").unwrap();
    Draft {
        id: None,
        kind: DraftKind::New,
        to: vec![format!("to-{MARK}@example.com")],
        cc: vec![format!("cc-{MARK}@example.com")],
        bcc: vec![format!("bcc-{MARK}@example.com")],
        subject: format!("Subject {MARK}"),
        html: format!("<p>Body {MARK}</p>"),
        text: String::new(),
        in_reply_to: None,
        references: None,
        forward_of: None,
        attachments: svc.attach_files(vec![file]).unwrap(),
        updated_at: 0,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    }
}

fn network_error() -> CoreError {
    AuthError::Network(format!("https://{MARK}.example.com/token?user={ME}")).into()
}

#[tokio::test(start_paused = true)]
async fn a_sync_with_errors_logs_no_mail_text() {
    let (log, _guard) = Log::start();
    let dir = tempfile::tempdir().unwrap();
    let mut fake = mailbox();
    let offline = Arc::new(AtomicBool::new(true));
    let svc = service(&dir, &fake, &FakeSmtp::new(), &offline, network_error);
    let sync = svc.start_sync().unwrap();
    // Long enough for the health warning.
    tokio::time::sleep(Duration::from_secs(400)).await;
    offline.store(false, Ordering::SeqCst);
    sync.wake_now();
    tokio::time::sleep(Duration::from_secs(60)).await;

    add_mail(&mut fake, 4..=4);
    tokio::time::sleep(Duration::from_secs(60)).await;
    fake.fail_command("MOVE", CoreError::Rejected(format!("no {MARK} for {ME}")));
    svc.act(2, Scope::Mail, Action::Trash).unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
    fake.fail_with(CoreError::Imap(format!("BYE {MARK} {ME}")));
    tokio::time::sleep(Duration::from_secs(600)).await;
    let _ = svc.search_local(MARK, 10).unwrap();
    sync.shutdown().await;

    log.check(&[
        "sync failed class=\"auth network\"",
        "IDLE connection failed class=\"auth network\"",
        "no successful sync for a while",
        "connected ms=",
        "changes from Gmail new=1 new_in_inbox=1",
        "bodies stored count=3",
        "action failed for good op=1 kind=\"trash\" class=\"rejected\"",
        "class=\"imap\"",
        "sync pass done ms=",
    ]);
}

#[tokio::test]
async fn a_failing_send_logs_no_mail_text() {
    let (log, _guard) = Log::start();
    let dir = tempfile::tempdir().unwrap();
    let fake = mailbox();
    let smtp = FakeSmtp::new();
    let online = Arc::new(AtomicBool::new(false));
    let svc = service(&dir, &fake, &smtp, &online, network_error);
    let later = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 1000;
    let text = format!("5.1.1 <to-{MARK}@example.com> unknown, sent by {ME}");
    for error in [
        SmtpError::Permanent(format!("550 {text}")),
        SmtpError::Transient(format!("421 {text}")),
        SmtpError::AfterData(text.clone()),
    ] {
        let saved = svc.save_draft(draft(&svc, &dir)).unwrap();
        svc.send(saved.id, saved.rev, false, UNDO_SEND_SECS)
            .unwrap();
        smtp.fail_next(error);
        assert_eq!(svc.send_due(later).await.unwrap(), 0);
    }

    log.check(&[
        "send failed for good draft=1 class=\"permanent\"",
        "send failed for now draft=2 class=\"transient\" failed_attempts=1 retry_in_s=30",
        "send failed for now draft=3 class=\"after_data\"",
    ]);
}
