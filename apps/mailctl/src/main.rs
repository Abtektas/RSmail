//! `mailctl`: drive the RSmail core from a terminal.

use rsmail_core::events::CoreEvent;
use rsmail_core::service::{MailService, default_data_dir};
use rsmail_core::store::{Category, Flags, View};
use rsmail_core::{AuthError, CoreError, Result};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage: mailctl <command>

  login --client <client_secret.json>
  sync [--once]
  list [--view inbox|promotions|starred|sent|spam|trash|all] [--limit 20]
  show <thread-id>
  search <query> [--limit 20]
  health

Data lives in ~/Library/Application Support/mailclient
(override with MAILCLIENT_DATA_DIR).";

#[tokio::main]
async fn main() -> ExitCode {
    // Die quietly when the reader goes away (`mailctl list | head`), like
    // other Unix tools, instead of panicking in `println!`.
    // SAFETY: called before any other thread runs Rust code that writes.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage) => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Core(CoreError::Auth(AuthError::InvalidGrant))) => {
            eprintln!("Not signed in (or the sign-in expired). Run: mailctl login --client <json>");
            ExitCode::FAILURE
        }
        Err(Failure::Core(CoreError::SyncBusy)) => {
            eprintln!("Another RSmail process is syncing this mailbox.");
            ExitCode::FAILURE
        }
        Err(Failure::Core(e)) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

enum Failure {
    Usage,
    Core(CoreError),
}

impl From<CoreError> for Failure {
    fn from(e: CoreError) -> Self {
        Failure::Core(e)
    }
}

fn data_dir() -> Result<PathBuf> {
    match std::env::var_os("MAILCLIENT_DATA_DIR") {
        Some(d) => Ok(PathBuf::from(d)),
        None => default_data_dir(),
    }
}

/// The value after `--name`, if present.
fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn limit(args: &[String]) -> std::result::Result<u32, Failure> {
    flag(args, "--limit").map_or(Ok(20), |v| v.parse().map_err(|_| Failure::Usage))
}

async fn run(args: &[String]) -> std::result::Result<(), Failure> {
    let Some(cmd) = args.first() else {
        return Err(Failure::Usage);
    };
    let rest = &args[1..];
    let dir = data_dir()?;
    match cmd.as_str() {
        "login" => {
            let client = flag(rest, "--client").ok_or(Failure::Usage)?;
            println!("Opening the browser for Google sign-in...");
            let svc = MailService::login(&dir, Path::new(client)).await?;
            println!("Signed in as {}. Next: mailctl sync", svc.email());
        }
        "sync" => {
            sync(
                &MailService::open(&dir)?,
                rest.iter().any(|a| a == "--once"),
            )
            .await?
        }
        "list" => {
            let view = match flag(rest, "--view").unwrap_or("inbox") {
                "inbox" => View::Inbox(Category::Primary),
                "promotions" => View::Inbox(Category::Promotions),
                "starred" => View::Starred,
                "sent" => View::Sent,
                "spam" => View::Spam,
                "trash" => View::Trash,
                "all" => View::All,
                _ => return Err(Failure::Usage),
            };
            let svc = MailService::open(&dir)?;
            for t in svc.list_threads(view, None, limit(rest)?)? {
                let unread = if t.unread_count > 0 { "*" } else { " " };
                let count = if t.message_count > 1 {
                    format!(" ({})", t.message_count)
                } else {
                    String::new()
                };
                println!(
                    "{} {:>20} {unread} {:<28} {}{count}",
                    fmt_date(t.last_date),
                    t.thrid,
                    clip(&t.participants, 28),
                    t.subject
                );
            }
        }
        "show" => {
            let thrid: u64 = rest
                .first()
                .and_then(|v| v.parse().ok())
                .ok_or(Failure::Usage)?;
            let svc = MailService::open(&dir)?;
            let thread = svc.get_thread(thrid)?;
            println!("{}\n", thread.subject);
            for m in thread.messages {
                println!("From: {}", m.from);
                if !m.to.is_empty() {
                    println!("To:   {}", m.to.join(", "));
                }
                println!(
                    "Date: {}{}",
                    fmt_date(m.date),
                    if m.flags.contains(Flags::SEEN) {
                        ""
                    } else {
                        "  (unread)"
                    }
                );
                let body = svc.get_message_body(m.gm_msgid).await?;
                println!(
                    "\n{}\n",
                    body.text.as_deref().unwrap_or("[no text body]").trim_end()
                );
                for p in &body.parts {
                    println!(
                        "  [{}] {} ({} bytes)",
                        p.mime,
                        p.filename.as_deref().unwrap_or("-"),
                        p.size
                    );
                }
                println!("{}", "-".repeat(60));
            }
        }
        "search" => {
            let q = rest
                .first()
                .filter(|q| !q.starts_with("--"))
                .ok_or(Failure::Usage)?;
            let svc = MailService::open(&dir)?;
            let limit = limit(rest)?;
            let print = |h: &rsmail_core::search::SearchHit| {
                let subject: String = h.subject.iter().map(|s| s.text.as_str()).collect();
                println!("{} {:<28} {}", fmt_date(h.date), clip(&h.from, 28), subject);
            };
            let local = svc.search_local(q, limit)?;
            local.iter().for_each(print);
            if local.len() < limit as usize {
                let shown: Vec<u64> = local.iter().map(|h| h.thrid).collect();
                let server = svc
                    .search_server(q, limit - local.len() as u32, &shown)
                    .await?;
                if !server.is_empty() {
                    println!("-- From Gmail --");
                    server.iter().for_each(print);
                }
            }
        }
        "health" => {
            let h = MailService::open(&dir)?.health()?;
            match h.last_success_at {
                Some(t) => println!("last sync:      {}", fmt_date(t)),
                None => println!("last sync:      never"),
            }
            println!("pending bodies: {}", h.pending_bodies);
            println!("pending ops:    {}", h.pending_ops);
            println!("failed ops:     {}", h.failed_ops);
            println!("warning:        {}", h.warning.as_deref().unwrap_or("none"));
        }
        _ => return Err(Failure::Usage),
    }
    Ok(())
}

async fn sync(svc: &MailService<rsmail_core::gmail::GmailSession>, once: bool) -> Result<()> {
    if once {
        let r = svc.sync_once().await?;
        println!(
            "{} new, {} changed, {} removed",
            r.new.len(),
            r.changed.len(),
            r.removed.len()
        );
        return Ok(());
    }
    let mut events = svc.subscribe();
    let handle = svc.start_sync()?;
    println!("Syncing. Ctrl-C to stop.");
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            ev = events.recv() => match ev {
                Ok(CoreEvent::NewMail(ids)) => {
                    for id in ids {
                        if let Ok(m) = svc.get_message(id) {
                            println!("new: {} | {}", clip(&m.from, 28), m.subject);
                        }
                    }
                }
                Ok(CoreEvent::SyncStatus(h)) => {
                    if let Some(w) = h.warning {
                        println!("warning: {w}");
                    }
                }
                Ok(CoreEvent::AuthRequired) => println!("Sign-in expired. Run: mailctl login ..."),
                Ok(CoreEvent::OpFailed { kind, subject, .. }) => {
                    println!("Action failed ({kind}): {subject}")
                }
                Ok(CoreEvent::SendFailed { reason, .. }) => println!("Send failed: {reason}"),
                Ok(CoreEvent::SendRetrying { reason, .. }) => {
                    println!("Not sent yet, will retry: {reason}")
                }
                Ok(CoreEvent::Sent { .. } | CoreEvent::OutboxChanged)
                | Ok(CoreEvent::ThreadsChanged(_))
                | Err(_) => {}
            },
        }
    }
    handle.shutdown().await;
    Ok(())
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

/// `YYYY-MM-DD HH:MM` in the local time zone.
fn fmt_date(ts: i64) -> String {
    let t: libc::time_t = ts;
    // SAFETY: `tm` is plain data; both pointers are valid for the call and
    // `localtime_r` writes only to `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return ts.to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn tzset();
    }

    #[test]
    fn formats_dates_in_local_time() {
        // The only test that reads the time zone.
        // SAFETY: no other thread reads the environment meanwhile.
        unsafe {
            std::env::set_var("TZ", "Europe/Oslo");
            tzset();
        }
        assert_eq!(fmt_date(0), "1970-01-01 01:00");
        assert_eq!(fmt_date(1_767_225_600), "2026-01-01 01:00");
        assert_eq!(fmt_date(837_596_665), "1996-07-17 11:44"); // summer time
    }

    #[test]
    fn clips_long_names() {
        assert_eq!(clip("Ayşe Yılmaz", 20), "Ayşe Yılmaz");
        assert_eq!(clip("abcdef", 4), "abc…");
    }
}
