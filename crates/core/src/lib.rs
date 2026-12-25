//! Headless core of Roligmail: Gmail sync, local storage and search.
//! It has no UI or Tauri dependency.

pub mod accounts;
pub mod auth;
pub mod blobs;
pub mod compose;
pub mod error;
pub mod events;
pub mod gmail;
pub mod lock;
pub mod microsoft;
pub mod mime;
pub mod ops;
pub mod outbox;
pub mod remote;
pub mod render;
pub mod repair;
pub mod search;
pub mod service;
pub mod session;
pub mod smime;
pub mod smtp;
pub mod store;
pub mod summary;
pub mod sync;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod translate;
pub mod update;

pub use error::{AuthError, CoreError, Result};

/// Crate version, for diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Row id of an account in the local database.
pub type AccountId = i64;

/// Row id of an IMAP folder in the local database.
pub type FolderId = i64;
