//! What users add themselves (`docs/customising.md`): `commands.toml` in
//! the data directory.
//!
//! The files are the user's, but may be copied from somewhere, and the mail
//! is a stranger's. So nothing here is code of the app: a command is another
//! program.

pub mod commands;
mod files;
pub mod runner;
