//! Test doubles. Built for this crate's tests and with the `testing`
//! feature.

mod fake_imap;
mod fake_smtp;

pub use fake_imap::FakeImap;
pub use fake_smtp::{FakeSmtp, SentMail};
