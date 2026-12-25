//! The log file: `~/Library/Logs/Roligmail/roligmail.<date>.log`, one a day (UTC).
//! On Linux in `$XDG_STATE_HOME/Roligmail`, which is `~/.local/state/Roligmail` if
//! unset.
//!
//! The user may share it, so a line holds only counts, ids, durations and
//! error classes. Never a subject, address, body, snippet, search text, file
//! name, URL or token, and never the text of an error, which can hold one:
//! use `CoreError::class`.

use std::path::{Path, PathBuf};
use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::writer::BoxMakeWriter;
use tracing_subscriber::layer::{Layer, SubscriberExt};

/// Today's file and those of the 7 days before.
const FILES: usize = 8;

/// Where the log files are.
fn log_dir() -> Option<PathBuf> {
    #[cfg(not(target_os = "macos"))]
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        && dir.is_absolute()
    {
        return Some(dir.join("Roligmail"));
    }
    let logs = if cfg!(target_os = "macos") {
        "Library/Logs/Roligmail"
    } else {
        ".local/state/Roligmail"
    };
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(logs))
}

/// The newest log file, if there is one.
pub fn newest_file() -> Option<PathBuf> {
    newest_in(&log_dir()?)
}

/// The names hold the date, so the last name is the newest file.
fn newest_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|f| {
            let name = f.file_name();
            let name = name.to_string_lossy();
            name.starts_with("roligmail.") && name.ends_with(".log")
        })
        .map(|f| f.path())
        .max()
}

/// Starts the log. Without a writable log directory the lines go to stderr.
pub fn start() {
    let file = log_dir().and_then(|dir| log_file(&dir).ok());
    let has_file = file.is_some();
    let writer = match file {
        Some(file) => BoxMakeWriter::new(file),
        None => BoxMakeWriter::new(std::io::stderr),
    };
    let level = level(std::env::var("ROLIGMAIL_LOG").ok().as_deref());
    // Not `init()`: that can also take in the records of the `log` crate.
    let _ = tracing::subscriber::set_global_default(subscriber(writer, level));
    if !has_file {
        tracing::warn!("no log file: the log directory is not writable");
    }
}

fn log_file(dir: &Path) -> Result<RollingFileAppender, InitError> {
    RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("roligmail")
        .filename_suffix("log")
        .max_log_files(FILES)
        .build(dir)
}

/// `ROLIGMAIL_LOG`: `off`, `error`, `warn`, `info`, `debug` or `trace`.
fn level(var: Option<&str>) -> LevelFilter {
    var.filter(|v| !v.is_empty())
        .and_then(|v| v.parse().ok())
        .unwrap_or(LevelFilter::INFO)
}

/// Takes only Roligmail's own lines, at every level: at `debug`, a library for
/// HTTP or IMAP may log what it sends and receives.
fn subscriber<W>(writer: W, level: LevelFilter) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let ours = Targets::new()
        .with_target("roligmail_core", level)
        .with_target("roligmail_desktop", level);
    let lines = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer);
    tracing_subscriber::registry().with(lines.with_filter(ours))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything in the files of `dir`, and how many there are.
    fn read(dir: &Path) -> (String, usize) {
        let files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        let text = files
            .iter()
            .map(|f| std::fs::read_to_string(f.path()).unwrap())
            .collect();
        (text, files.len())
    }

    #[test]
    fn only_our_lines_reach_the_file() {
        let dir = tempfile::tempdir().unwrap();
        // Made on the first start.
        let logs = dir.path().join("Logs/Roligmail");
        let log = subscriber(log_file(&logs).unwrap(), LevelFilter::INFO);
        tracing::subscriber::with_default(log, || {
            tracing::info!(count = 3, "ours");
            tracing::info!(target: "roligmail_core::outbox", "core");
            tracing::debug!("too detailed");
            tracing::error!(target: "hyper::client", "a library");
        });
        let (text, files) = read(&logs);
        assert_eq!(files, 1);
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.contains("INFO roligmail_desktop::logging::tests: ours count=3"));
        assert!(text.contains("roligmail_core::outbox: core"));
    }

    #[test]
    fn a_library_stays_out_at_trace_too() {
        let dir = tempfile::tempdir().unwrap();
        let log = subscriber(log_file(dir.path()).unwrap(), LevelFilter::TRACE);
        tracing::subscriber::with_default(log, || {
            tracing::trace!("ours");
            tracing::error!(target: "hyper::client", "a library");
        });
        let (text, _) = read(dir.path());
        assert!(text.contains("ours") && !text.contains("a library"));
    }

    #[test]
    fn old_files_are_removed_and_other_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=9 {
            let name = format!("roligmail.2020-01-0{day}.log");
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "").unwrap();
        log_file(dir.path()).unwrap();
        assert_eq!(read(dir.path()).1, FILES + 1);
        assert!(dir.path().join("notes.txt").exists());
    }

    #[test]
    fn the_newest_log_file_is_found() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(newest_in(dir.path()), None);
        assert_eq!(newest_in(&dir.path().join("missing")), None);
        for name in [
            "roligmail.2026-12-22.log",
            "roligmail.2027-01-01.log",
            "zzz.log",
            "roligmail.txt",
        ] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let newest = dir.path().join("roligmail.2027-01-01.log");
        assert_eq!(newest_in(dir.path()), Some(newest));
    }

    #[test]
    fn a_directory_that_cannot_be_made_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(log_file(&file.join("Roligmail")).is_err());
    }

    #[test]
    fn the_variable_sets_the_level() {
        assert_eq!(level(None), LevelFilter::INFO);
        assert_eq!(level(Some("")), LevelFilter::INFO);
        assert_eq!(level(Some("roligmail_core=trace")), LevelFilter::INFO);
        assert_eq!(level(Some("DEBUG")), LevelFilter::DEBUG);
        assert_eq!(level(Some("off")), LevelFilter::OFF);
    }
}
