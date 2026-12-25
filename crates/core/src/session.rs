//! The connection of an account, whoever its provider is.

use crate::Result;
use crate::gmail::{FlagUpdate, GmailSession, Idle, IdleOutcome, ImapOps, SelectInfo, SpecialUse};
use crate::microsoft::GraphSession;
use crate::store::{Flags, MessageMeta};
use std::ops::RangeInclusive;
use std::time::Duration;

pub enum Session {
    Gmail(Box<GmailSession>),
    Microsoft(GraphSession),
}

/// The same call on the connection inside.
macro_rules! either {
    ($self:ident, $s:ident => $call:expr) => {
        match $self {
            Session::Gmail($s) => $call.await,
            Session::Microsoft($s) => $call.await,
        }
    };
}

impl ImapOps for Session {
    async fn select(&mut self, folder: SpecialUse) -> Result<SelectInfo> {
        either!(self, s => s.select(folder))
    }

    async fn fetch_meta(&mut self, uids: RangeInclusive<u32>) -> Result<Vec<MessageMeta>> {
        either!(self, s => s.fetch_meta(uids))
    }

    async fn fetch_changed(
        &mut self,
        since_modseq: u64,
        uids: RangeInclusive<u32>,
    ) -> Result<Vec<FlagUpdate>> {
        either!(self, s => s.fetch_changed(since_modseq, uids))
    }

    async fn search_all_uids(&mut self) -> Result<Vec<u32>> {
        either!(self, s => s.search_all_uids())
    }

    async fn search_raw(&mut self, query: &str) -> Result<Vec<u32>> {
        either!(self, s => s.search_raw(query))
    }

    async fn search_raw_in(&mut self, uids: RangeInclusive<u32>, query: &str) -> Result<Vec<u32>> {
        either!(self, s => s.search_raw_in(uids, query))
    }

    async fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        either!(self, s => s.fetch_raw(uid))
    }

    async fn store_labels(&mut self, uids: &[u32], add: bool, labels: &[&str]) -> Result<Vec<u32>> {
        either!(self, s => s.store_labels(uids, add, labels))
    }

    async fn store_flags(&mut self, uids: &[u32], add: bool, flags: Flags) -> Result<Vec<u32>> {
        either!(self, s => s.store_flags(uids, add, flags))
    }

    async fn move_uids(&mut self, uids: &[u32], to: SpecialUse) -> Result<Vec<(u32, u32)>> {
        either!(self, s => s.move_uids(uids, to))
    }

    async fn expunge_uids(&mut self, uids: &[u32]) -> Result<()> {
        either!(self, s => s.expunge_uids(uids))
    }

    async fn search_msgid(&mut self, gm_msgid: u64) -> Result<Option<u32>> {
        either!(self, s => s.search_msgid(gm_msgid))
    }

    async fn search_thrid(&mut self, gm_thrid: u64) -> Result<Vec<u32>> {
        either!(self, s => s.search_thrid(gm_thrid))
    }

    async fn search_message_id(&mut self, id: &str) -> Result<Vec<u32>> {
        either!(self, s => s.search_message_id(id))
    }

    async fn append_draft(&mut self, raw: &[u8]) -> Result<()> {
        either!(self, s => s.append_draft(raw))
    }
}

impl Idle for Session {
    async fn idle_wait(&mut self, max: Duration) -> Result<IdleOutcome> {
        either!(self, s => s.idle_wait(max))
    }
}
