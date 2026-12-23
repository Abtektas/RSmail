//! macOS file hand-off: Gatekeeper quarantine on files written from mail,
//! and safe file names. Also the App Nap guard, the start and end of
//! fullscreen, and waking from sleep.

use block2::RcBlock;
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use objc2_foundation::{
    NSActivityOptions, NSNotification, NSNotificationCenter, NSProcessInfo, NSString,
};
use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;

const MAX_NAME: usize = 200;

/// Keeps App Nap from slowing the sync timers while the window is hidden.
/// The Mac may still sleep when idle. Lasts until the app quits.
pub fn prevent_app_nap() {
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Roligmail syncs mail in the background"),
    );
    // The activity must outlive this call: the token is never released.
    std::mem::forget(activity);
}

/// Calls `f` on the main thread each time a window is about to enter
/// fullscreen, still in its old place. Lasts until the app quits.
pub fn on_fullscreen_enter(f: impl Fn() + Send + Sync + 'static) {
    on_window_event("NSWindowWillEnterFullScreenNotification", f);
}

/// Calls `f` on the main thread each time a window has left fullscreen, its
/// animation included. Lasts until the app quits.
pub fn on_fullscreen_exit(f: impl Fn() + Send + Sync + 'static) {
    on_window_event("NSWindowDidExitFullScreenNotification", f);
}

/// `name` is a window notification, which AppKit posts on the main thread.
fn on_window_event(name: &str, f: impl Fn() + Send + Sync + 'static) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| f());
    // SAFETY: the block takes the notification it is declared with, and is
    // `Send` and `Sync`.
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&NSString::from_str(name)),
            None,
            None,
            &block,
        )
    };
    // The observer must outlive this call: it is never removed.
    std::mem::forget(observer);
}

/// Calls `f` each time the Mac has woken from sleep. Lasts until the app quits.
pub fn on_wake(f: impl Fn() + Send + Sync + 'static) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| f());
    // The workspace has its own center; the default one never hears of this.
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: the block takes the notification it is declared with, and is
    // `Send` and `Sync`, so any thread may call it.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidWakeNotification),
            None,
            None,
            &block,
        )
    };
    // The observer must outlive this call: it is never removed.
    std::mem::forget(observer);
}

/// Marks `path` as downloaded by Roligmail, so Gatekeeper checks it before it
/// runs: `com.apple.quarantine = 0081;<hex unix time>;Roligmail;`.
pub fn set_quarantine(path: &Path) -> io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let value = format!("0081;{now:x};Roligmail;");
    let p = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let name = c"com.apple.quarantine";
    // SAFETY: both strings are NUL-terminated and outlive the call; the
    // value pointer and length describe one live buffer.
    let rc = unsafe {
        libc::setxattr(
            p.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A file name that stays inside the folder it is written to: the last
/// path component, no leading dots, no control or `:` characters, at most
/// 200 bytes with the extension kept.
pub fn sanitize_filename(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .map(|c| if c.is_control() || c == ':' { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() {
        return "attachment".to_owned();
    }
    if trimmed.len() <= MAX_NAME {
        return trimmed.to_owned();
    }
    let (stem, ext) = match trimmed.rfind('.') {
        Some(i) if trimmed.len() - i <= 16 => (&trimmed[..i], &trimmed[i..]),
        _ => (trimmed, ""),
    };
    let mut cut = MAX_NAME - ext.len();
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ext}", &stem[..cut])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarantine_xattr_written() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.pdf");
        std::fs::write(&p, b"%PDF").unwrap();
        set_quarantine(&p).unwrap();
        let out = std::process::Command::new("xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&p)
            .output()
            .unwrap();
        assert!(out.status.success());
        let v = String::from_utf8(out.stdout).unwrap();
        assert!(v.starts_with("0081;"), "{v}");
        assert!(v.trim_end().ends_with(";Roligmail;"), "{v}");
    }

    #[test]
    fn sanitises_filenames() {
        assert_eq!(sanitize_filename("../../x.pdf"), "x.pdf");
        assert_eq!(sanitize_filename(".hidden"), "hidden");
        assert_eq!(sanitize_filename("a/b\\c.txt"), "c.txt");
        assert_eq!(sanitize_filename("a:b\0c.txt"), "a_b_c.txt");
        assert_eq!(sanitize_filename(""), "attachment");
        assert_eq!(sanitize_filename(".."), "attachment");
        let long = format!("{}.pdf", "x".repeat(300));
        let s = sanitize_filename(&long);
        assert!(s.len() <= 200 && s.ends_with(".pdf"), "{s}");
        assert_eq!(sanitize_filename("şubat ödeme.pdf"), "şubat ödeme.pdf");
    }
}
