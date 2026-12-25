//! Holds a quit until the window has saved what was typed. Cmd+Q, the Dock,
//! AppleScript and a logout all end in AppKit's `terminate:`, for which Tauri
//! has no event before it is too late to wait.

use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
use objc2_foundation::{NSObjectNSThreadPerformAdditions, NSOperationQueue};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::AppHandle;

/// How long the window gets. A hung window must not keep the app, or a
/// logout, from ending.
const WAIT: Duration = Duration::from_secs(3);

static ASK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static WAITING: AtomicBool = AtomicBool::new(false);

/// Calls `ask` on the main thread when the app is about to quit. It then
/// quits at [`ready`], or after [`WAIT`]. Call once, on the main thread, when
/// the app has its delegate.
pub fn hold(_: &AppHandle, ask: impl Fn() + Send + Sync + 'static) {
    let added = MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).delegate())
        .is_some_and(|delegate| {
            let delegate: &AnyObject = (*delegate).as_ref();
            let imp: extern "C-unwind" fn(_, _, _) -> _ = should_terminate;
            // SAFETY: the function has the signature that the type string and
            // `NSApplicationDelegate` give for this method: an unsigned long
            // from an object. A class that has the method keeps its own.
            unsafe {
                let imp = std::mem::transmute::<
                    extern "C-unwind" fn(
                        *mut AnyObject,
                        Sel,
                        *mut AnyObject,
                    ) -> NSApplicationTerminateReply,
                    Imp,
                >(imp);
                objc2::ffi::class_addMethod(
                    std::ptr::from_ref(delegate.class()).cast_mut(),
                    sel!(applicationShouldTerminate:),
                    imp,
                    c"Q@:@".as_ptr(),
                )
                .as_bool()
            }
        });
    if !added || ASK.set(Box::new(ask)).is_err() {
        tracing::warn!("quitting does not wait for the window");
    }
}

extern "C-unwind" fn should_terminate(
    _delegate: *mut AnyObject,
    _: Sel,
    _app: *mut AnyObject,
) -> NSApplicationTerminateReply {
    let Some(ask) = ASK.get() else {
        return NSApplicationTerminateReply::TerminateNow;
    };
    // A second request: the first one is about to end the app.
    if WAITING.swap(true, Ordering::SeqCst) {
        return NSApplicationTerminateReply::TerminateCancel;
    }
    std::thread::spawn(|| {
        std::thread::sleep(WAIT);
        if WAITING.load(Ordering::SeqCst) {
            tracing::warn!("the window did not answer before the quit");
            ready();
        }
    });
    ask();
    NSApplicationTerminateReply::TerminateLater
}

/// The window has saved: ends the wait. Does nothing if no quit waits.
pub fn ready() {
    // Later, on the main thread: AppKit must not get the answer before
    // `should_terminate` has returned.
    let block = block2::RcBlock::new(|| {
        if let Some(mtm) = MainThreadMarker::new()
            && WAITING.swap(false, Ordering::SeqCst)
        {
            NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true);
        }
    });
    // SAFETY: the block captures nothing, so any thread may run it.
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
}

/// Quits the way Cmd+Q does. Not at once: AppKit runs its own loop while it
/// waits, and Tauri handles no event in it if one is being handled now.
pub fn quit(app: &AppHandle) {
    let Some(mtm) = MainThreadMarker::new() else {
        return app.exit(0);
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: `terminate:` takes any sender, also none.
    unsafe {
        app.performSelectorOnMainThread_withObject_waitUntilDone(sel!(terminate:), None, false);
    }
}
