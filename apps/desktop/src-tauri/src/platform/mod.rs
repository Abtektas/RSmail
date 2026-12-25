//! Operating-system specifics. macOS and Linux have the same functions, each
//! in files of its own.

pub mod files;
mod note;

#[cfg(target_os = "macos")]
pub mod notifications;
#[cfg(target_os = "macos")]
pub mod quit;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub mod system;

#[cfg(target_os = "linux")]
#[path = "linux/notifications.rs"]
pub mod notifications;
#[cfg(target_os = "linux")]
#[path = "linux/quit.rs"]
pub mod quit;
#[cfg(target_os = "linux")]
#[path = "linux/system.rs"]
pub mod system;
