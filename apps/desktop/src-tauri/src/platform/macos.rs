//! macOS file hand-off: Gatekeeper quarantine on files written from mail.
//! Also the App Nap guard, the start and end of fullscreen, waking from sleep
//! and the user's language.

use block2::RcBlock;
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use objc2_foundation::{
    NSActivityOptions, NSLocale, NSNotification, NSNotificationCenter, NSProcessInfo, NSString,
};
use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;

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

/// The first language in the settings of macOS, such as `nb-NO`.
pub fn language() -> Option<String> {
    let first = NSLocale::preferredLanguages().firstObject()?;
    Some(first.to_string())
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
}
