//! Translation of a mail on this Mac. No text leaves it.
//!
//! [`crate::render::render_translated`] builds the translated document and
//! [`with_macos`] is the translator it uses in the app.

use crate::{CoreError, Result};
use rsmail_apple_bridge as bridge;

pub use bridge::{Availability, Cancel, Outcome, Stopped};

/// Part of the cache key. Raise it when the translator changes, so that mails
/// are translated again.
pub const VERSION: u32 = 1;

/// Whether macOS can translate between two languages (BCP 47 codes) now.
/// Blocks for a short time and needs the main loop of the app: call it from a
/// worker thread, never from the main thread.
pub fn availability(source: &str, target: &str) -> Result<Availability> {
    bridge::availability(source, target).map_err(|_| CoreError::Translate)
}

/// Translates with macOS, from `source` to `target`, until `cancel`. The same
/// rules as for [`availability`] hold for calling it.
pub fn with_macos<'a>(
    source: &'a str,
    target: &'a str,
    cancel: &'a Cancel,
) -> impl FnMut(&[String]) -> Result<Outcome<Vec<String>>> + 'a {
    move |texts| bridge::translate(texts, source, target, cancel).map_err(|_| CoreError::Translate)
}
