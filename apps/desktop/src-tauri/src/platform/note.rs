//! What a notification is, on every system.

/// One notification. A new one replaces a delivered one with the same `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Between the title and the body.
    pub subtitle: Option<String>,
    pub body: String,
}

/// What System Settings allows now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Only macOS asks the user.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Permission {
    /// Not running from a bundle: there is nothing to allow.
    Unavailable,
    NotAsked,
    Denied,
    Allowed,
    /// macOS did not answer in time.
    Unknown,
}
