//! Holds a quit until the window has saved what was typed. The menus and a
//! signal that ends the app, such as the one of a logout, come through here.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::AppHandle;
use tokio::signal::unix::{SignalKind, signal};

/// How long the window gets. A hung window must not keep the app, or a
/// logout, from ending.
const WAIT: Duration = Duration::from_secs(3);

struct Hold {
    app: AppHandle,
    ask: Box<dyn Fn() + Send + Sync>,
}

static HOLD: OnceLock<Hold> = OnceLock::new();
static WAITING: AtomicBool = AtomicBool::new(false);

/// Calls `ask` when the app is about to quit. It then quits at [`ready`], or
/// after [`WAIT`]. Call once.
pub fn hold(app: &AppHandle, ask: impl Fn() + Send + Sync + 'static) {
    let hold = Hold {
        app: app.clone(),
        ask: Box::new(ask),
    };
    if HOLD.set(hold).is_err() {
        tracing::warn!("quitting does not wait for the window");
    }
    for kind in [
        SignalKind::terminate(),
        SignalKind::interrupt(),
        SignalKind::hangup(),
    ] {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            match signal(kind) {
                Ok(mut signals) => {
                    while signals.recv().await.is_some() {
                        quit(&app);
                    }
                }
                Err(_) => tracing::warn!("a signal ends the app without saving"),
            }
        });
    }
}

/// The window has saved: ends the wait. Does nothing if no quit waits.
pub fn ready() {
    if let Some(hold) = HOLD.get()
        && WAITING.swap(false, Ordering::SeqCst)
    {
        hold.app.exit(0);
    }
}

pub fn quit(app: &AppHandle) {
    let Some(hold) = HOLD.get() else {
        return app.exit(0);
    };
    // A second request: the first one is about to end the app.
    if WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(WAIT);
        if WAITING.load(Ordering::SeqCst) {
            tracing::warn!("the window did not answer before the quit");
            ready();
        }
    });
    (hold.ask)();
}
