//! Headless core of RSmail: Gmail sync, local storage and search.
//! It has no UI or Tauri dependency.

pub mod auth;
pub mod blobs;
pub mod error;
pub mod search;
pub mod store;

pub use error::{AuthError, CoreError, Result};

/// Crate version, for diagnostics.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Row id of an account in the local database.
pub type AccountId = i64;

/// Row id of an IMAP folder in the local database.
pub type FolderId = i64;
