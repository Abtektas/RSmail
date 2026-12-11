//! Gmail over IMAP: the operations sync needs, and the real session.

pub mod labels;
mod parse;
mod session;

pub use session::GmailSession;

use crate::Result;
use crate::store::{Flags, MessageMeta};
use std::future::Future;
use std::ops::RangeInclusive;

/// The folders we sync, found by their special-use attribute (RFC 6154),
/// never by their localised name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpecialUse {
    /// `[Gmail]/All Mail`: every message except Spam and Trash.
    All,
    Junk,
    Trash,
}

impl SpecialUse {
    /// Initial sync order: everything first, then Spam and Trash.
    pub const SYNCED: [SpecialUse; 3] = [SpecialUse::All, SpecialUse::Junk, SpecialUse::Trash];

    pub fn attr(self) -> &'static str {
        match self {
            SpecialUse::All => "\\All",
            SpecialUse::Junk => "\\Junk",
            SpecialUse::Trash => "\\Trash",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectInfo {
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub highestmodseq: u64,
    pub exists: u32,
}

/// Mutable state of a message that changed since a MODSEQ.
#[derive(Debug, Clone, PartialEq)]
pub struct FlagUpdate {
    pub uid: u32,
    pub flags: Flags,
    pub labels: Vec<String>,
    pub modseq: u64,
}

/// What the sync engine needs from an IMAP connection. Every method works
/// on the folder chosen by the last `select`.
pub trait ImapOps {
    fn select(&mut self, folder: SpecialUse) -> impl Future<Output = Result<SelectInfo>> + Send;
    fn fetch_meta(
        &mut self,
        uids: RangeInclusive<u32>,
    ) -> impl Future<Output = Result<Vec<MessageMeta>>> + Send;
    fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> impl Future<Output = Result<Vec<FlagUpdate>>> + Send;
    fn search_all_uids(&mut self) -> impl Future<Output = Result<Vec<u32>>> + Send;
    /// `UID SEARCH X-GM-RAW`, Gmail's own search syntax.
    fn search_raw(&mut self, gmail_query: &str) -> impl Future<Output = Result<Vec<u32>>> + Send;
    /// The whole RFC 822 message (`BODY.PEEK[]`).
    fn fetch_raw(&mut self, uid: u32) -> impl Future<Output = Result<Vec<u8>>> + Send;
}
