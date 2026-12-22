//! The macOS notification center (`UNUserNotificationCenter`).
//!
//! It exists only for an app bundle: outside one, the first call ends the
//! process. Check [`available`] before anything else here.

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

/// Longest wait for the list of delivered notifications.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// One notification. A new one replaces a delivered one with the same `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Whether the app runs from a bundle.
pub fn available() -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

struct Ivars {
    clicked: Box<dyn Fn(String) + Send + Sync>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing rules, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "RSmailNotificationDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Without this, macOS shows nothing while the app is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            // SAFETY: a constant of the framework.
            let click = unsafe { UNNotificationDefaultActionIdentifier };
            if *response.actionIdentifier() == *click {
                let id = response.notification().request().identifier();
                (self.ivars().clicked)(id.to_string());
            }
            done.call(());
        }
    }
);

/// Calls `f` with the id of each clicked notification. Set it before the
/// app has finished launching, or the click that launched it is lost.
pub fn on_click(f: impl Fn(String) + Send + Sync + 'static) {
    let this = Delegate::alloc().set_ivars(Ivars {
        clicked: Box::new(f),
    });
    // SAFETY: `init` of `NSObject`.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
    center().setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center keeps only a weak reference: the delegate is never released.
    std::mem::forget(delegate);
}

/// Asks for permission. macOS shows the prompt once and then remembers the
/// answer. What it reports here is not reliable (`docs/spike-results.md`).
pub fn ask() {
    let block = RcBlock::new(|_: Bool, _: *mut NSError| {});
    center().requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &block,
    );
}

pub fn post(note: &Note) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&note.title));
    content.setBody(&NSString::from_str(&note.body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&note.id),
        &content,
        None,
    );
    let block = RcBlock::new(|error: *mut NSError| {
        // SAFETY: null, or an error that lives as long as this call.
        if let Some(e) = unsafe { error.as_ref() } {
            tracing::warn!(domain = %e.domain(), code = e.code(), "notification not posted");
        }
    });
    center().addNotificationRequest_withCompletionHandler(&request, Some(&block));
}

/// The ids of the notifications still in Notification Center. Waits for
/// macOS: not for the main thread.
pub fn delivered() -> Vec<String> {
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |list: NonNull<NSArray<UNNotification>>| {
        // SAFETY: the array lives as long as this call.
        let list = unsafe { list.as_ref() };
        let ids = list.iter().map(|n| n.request().identifier().to_string());
        let _ = tx.send(ids.collect());
    });
    center().getDeliveredNotificationsWithCompletionHandler(&block);
    rx.recv_timeout(LIST_TIMEOUT).unwrap_or_default()
}

pub fn withdraw(ids: &[String]) {
    let ids: Vec<_> = ids.iter().map(|id| NSString::from_str(id)).collect();
    center().removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&ids));
}
