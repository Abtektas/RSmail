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
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

/// Longest wait for an answer from macOS.
const TIMEOUT: Duration = Duration::from_secs(5);

/// One notification. A new one replaces a delivered one with the same `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Between the title and the body.
    pub subtitle: Option<String>,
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
    #[name = "RoligmailNotificationDelegate"]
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

/// What System Settings allows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// Not running from a bundle: there is nothing to allow.
    Unavailable,
    NotAsked,
    Denied,
    Allowed,
    /// macOS did not answer in time.
    Unknown,
}

impl From<UNAuthorizationStatus> for Permission {
    fn from(status: UNAuthorizationStatus) -> Self {
        match status {
            UNAuthorizationStatus::NotDetermined => Self::NotAsked,
            UNAuthorizationStatus::Denied => Self::Denied,
            UNAuthorizationStatus::Authorized
            | UNAuthorizationStatus::Provisional
            | UNAuthorizationStatus::Ephemeral => Self::Allowed,
            _ => Self::Unknown,
        }
    }
}

/// Reads the permission. Safe outside a bundle. Waits for macOS: not for
/// the main thread.
pub fn permission() -> Permission {
    if !available() {
        return Permission::Unavailable;
    }
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the settings live as long as this call.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let _ = tx.send(status.into());
    });
    center().getNotificationSettingsWithCompletionHandler(&block);
    rx.recv_timeout(TIMEOUT).unwrap_or(Permission::Unknown)
}

pub fn post(note: &Note, sound: bool) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&note.title));
    if let Some(subtitle) = &note.subtitle {
        content.setSubtitle(&NSString::from_str(subtitle));
    }
    content.setBody(&NSString::from_str(&note.body));
    if sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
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
    rx.recv_timeout(TIMEOUT).unwrap_or_default()
}

pub fn withdraw(ids: &[String]) {
    let ids: Vec<_> = ids.iter().map(|id| NSString::from_str(id)).collect();
    center().removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&ids));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test` does not run from a bundle; asking macOS would end it.
    #[test]
    fn permission_is_unavailable_outside_a_bundle() {
        assert_eq!(permission(), Permission::Unavailable);
    }

    #[test]
    fn only_a_refusal_counts_as_denied() {
        let of = |s| Permission::from(UNAuthorizationStatus(s));
        assert_eq!(of(0), Permission::NotAsked);
        assert_eq!(of(1), Permission::Denied);
        assert_eq!(of(2), Permission::Allowed);
        assert_eq!(of(3), Permission::Allowed);
        assert_eq!(of(99), Permission::Unknown);
    }
}
