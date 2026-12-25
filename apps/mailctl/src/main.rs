//! `mailctl`: drive the Roligmail core from a terminal.

use roligmail_core::accounts::AccountNo;
use roligmail_core::events::CoreEvent;
use roligmail_core::service::{MailService, default_data_dir};
use roligmail_core::store::{Category, Flags, Sender, View};
use roligmail_core::{AuthError, CoreError, Result};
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

Data lives in ~/Library/Application Support/mailclient, on Linux in ~/.local/share/mailclient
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
        Err(Failure::Core(CoreError::Auth(
            AuthError::InvalidGrant | AuthError::PasswordRejected,
        ))) => {
            eprintln!("Not signed in (or the sign-in expired). {SIGN_IN}");
            ExitCode::FAILURE
        }
        Err(Failure::Core(CoreError::SyncBusy)) => {
            eprintln!("Another Roligmail process is syncing this mailbox.");
            ExitCode::FAILURE
        }
        Err(Failure::Core(e)) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

const SIGN_IN: &str = "Sign in in the Roligmail app, or run: mailctl login --client <json>";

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
            let svc = MailService::login(&dir, Some(AccountNo::FIRST), Path::new(client)).await?;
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
                    clip(&term_line(&names(&t.participants)), 28),
                    term_line(&t.subject)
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
            println!("{}\n", term_line(&thread.subject));
            for m in thread.messages {
                println!("From: {}", term_line(&m.from.raw));
                if !m.to.is_empty() {
                    println!("To:   {}", term_line(&m.to.join(", ")));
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
                    term_text(body.text.as_deref().unwrap_or("[no text body]").trim_end())
                );
                for p in &body.parts {
                    println!(
                        "  [{}] {} ({} bytes)",
                        term_line(&p.mime),
                        term_line(p.filename.as_deref().unwrap_or("-")),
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
            let print = |h: &roligmail_core::search::SearchHit| {
                let subject: String = h.subject.iter().map(|s| s.text.as_str()).collect();
                println!(
                    "{} {:<28} {}",
                    fmt_date(h.date),
                    clip(&term_line(&h.from.raw), 28),
                    term_line(&subject)
                );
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

async fn sync(svc: &MailService<roligmail_core::gmail::GmailSession>, once: bool) -> Result<()> {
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
                            println!(
                                "new: {} | {}",
                                clip(&term_line(&m.from.raw), 28),
                                term_line(&m.subject)
                            );
                        }
                    }
                }
                Ok(CoreEvent::SyncStatus(h)) => {
                    if let Some(w) = h.warning {
                        println!("warning: {w}");
                    }
                }
                Ok(CoreEvent::AuthRequired) => println!("Sign-in expired. {SIGN_IN}"),
                Ok(CoreEvent::OpFailed { kind, subject, .. }) => {
                    println!("Action failed ({kind}): {}", term_line(&subject))
                }
                Ok(CoreEvent::SendFailed { reason, .. }) => {
                    println!("Send failed: {}", term_line(&reason))
                }
                Ok(CoreEvent::SendRetrying { reason, .. }) => {
                    println!("Not sent yet, will retry: {}", term_line(&reason))
                }
                Ok(CoreEvent::Sent { .. } | CoreEvent::OutboxChanged | CoreEvent::DraftsChanged)
                | Ok(CoreEvent::ThreadsChanged(_))
                | Err(_) => {}
            },
        }
    }
    handle.shutdown().await;
    Ok(())
}

fn names(senders: &[Sender]) -> String {
    let names: Vec<&str> = senders.iter().map(|s| s.raw.as_str()).collect();
    names.join(", ")
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

/// Mail text for a one-line terminal field (subject, address, file name).
/// Control characters (C0 including line breaks, DEL, C1) and bidi
/// overrides become visible escapes such as `\x1b`, so a sender cannot
/// send escape sequences to the terminal or fake extra lines. Tabs stay.
fn term_line(s: &str) -> String {
    escape_controls(s, false)
}

/// Like [`term_line`] for a multi-line mail body: `\n` and `\r\n` stay.
fn term_text(s: &str) -> String {
    escape_controls(s, true)
}

fn escape_controls(s: &str, keep_line_breaks: bool) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let line_break = c == '\n' || (c == '\r' && chars.peek() == Some(&'\n'));
        let bidi = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c == '\t' || (keep_line_breaks && line_break) || !(c.is_control() || bidi) {
            out.push(c);
        } else if bidi {
            let _ = write!(out, "\\u{{{:04x}}}", c as u32);
        } else {
            let _ = write!(out, "\\x{:02x}", c as u32);
        }
    }
    out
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

    #[test]
    fn escapes_terminal_controls_in_one_line_fields() {
        assert_eq!(term_line("Ayşe Yılmaz\t<a@b.c>"), "Ayşe Yılmaz\t<a@b.c>");
        assert_eq!(term_line("\x1b[2J\x1b[Hhi"), "\\x1b[2J\\x1b[Hhi");
        assert_eq!(
            term_line("\x1b]52;c;ZWNobyBoaQ==\x07"),
            "\\x1b]52;c;ZWNobyBoaQ==\\x07"
        );
        assert_eq!(term_line("a\u{9b}31mb\u{7f}"), "a\\x9b31mb\\x7f");
        assert_eq!(term_line("x\r\nFrom: fake"), "x\\x0d\\x0aFrom: fake");
        assert_eq!(term_line("inv\u{202e}fdp.exe"), "inv\\u{202e}fdp.exe");
        assert_eq!(term_line("\u{2066}a\u{2069}"), "\\u{2066}a\\u{2069}");
    }

    #[test]
    fn keeps_line_breaks_in_bodies() {
        assert_eq!(term_text("Hi,\r\n\tthanks\nBye"), "Hi,\r\n\tthanks\nBye");
        assert_eq!(term_text("pay A\rpay B"), "pay A\\x0dpay B");
        assert_eq!(term_text("a\x1b]0;title\x07\n"), "a\\x1b]0;title\\x07\n");
    }
}
