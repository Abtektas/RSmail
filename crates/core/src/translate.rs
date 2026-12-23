//! Translation of a mail on this Mac. No text leaves it.
//!
//! [`crate::render::render_translated`] builds the translated document and
//! [`with_macos`] is the translator it uses in the app;
//! [`crate::store::Store::translation`] keeps the texts.

use crate::mime::ParsedMessage;
use crate::{CoreError, Result, render};
use roligmail_apple_bridge as bridge;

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

/// Shorter or less certain than this, a guess is wrong too often: "Ses vi i
/// morgen?" (Norwegian) is Danish with 0.82. No guess is better, because a
/// translation from the wrong language looks right.
const MIN_LETTERS: usize = 12;
const MIN_LIKELY: f64 = 0.85;

/// The language of a mail as a BCP 47 code (`nb`, `tr`, `en`), or `None` when
/// it is not clear. Any thread may call it.
pub fn language(parsed: &ParsedMessage) -> Option<String> {
    language_of(&render::reading_text(parsed))
}

/// [`language`] of a text.
pub(crate) fn language_of(text: &str) -> Option<String> {
    // A few paragraphs are enough.
    let text: String = text.chars().take(4000).collect();
    if text.chars().filter(|c| c.is_alphabetic()).count() < MIN_LETTERS {
        return None;
    }
    bridge::language(&text)
        .filter(|(_, likely)| *likely >= MIN_LIKELY)
        .map(|(code, _)| code)
}
