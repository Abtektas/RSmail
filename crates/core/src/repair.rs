//! One-time repair of snippets and search entries made from body text that
//! still held markup.
//!
//! The database keeps no copy of the body text, so both are built again from
//! the raw message.

use crate::blobs::BlobStore;
use crate::events::{CoreEvent, EventBus};
use crate::store::Store;
use crate::{Result, mime};
use std::time::Duration;

/// `kv` key set once every downloaded message was looked at.
const DONE_KEY: &str = "body_text_rebuilt";
/// Messages read at a time.
const READ_BATCH: u32 = 200;
/// Messages written per transaction, and the pause after each. The sync and
/// the user's actions write to the same database: SQLite looks for a free
/// lock at most 100 ms apart, so a waiting writer gets its turn in the pause.
const WRITE_BATCH: usize = 20;
const PAUSE: Duration = Duration::from_millis(110);

/// Rebuilds the snippet and the search entry of each message whose body text
/// holds HTML or entities. Does nothing after it ran to the end once; a run
/// that was cut off starts over. It sleeps between writes, so it needs a
/// thread of its own.
pub fn rebuild_body_text(store: &mut Store, blobs: &BlobStore, bus: &EventBus) -> Result<()> {
    if store.kv_get(DONE_KEY)?.is_some() {
        return Ok(());
    }
    let mut after_id = 0;
    loop {
        let rows = store.body_blobs(after_id, READ_BATCH)?;
        let Some((last, _)) = rows.last() else {
            break;
        };
        after_id = *last;
        let rebuilt: Vec<_> = rows
            .into_iter()
            .filter_map(|(id, hash)| {
                // A missing or damaged blob keeps what is stored.
                let raw = blobs.get(&hash).ok()?;
                let text = mime::parse(&raw).text?;
                let readable = mime::readable_text(&text);
                let same = text.split_whitespace().eq(readable.split_whitespace());
                (!same).then_some((id, hash, readable))
            })
            .collect();
        for part in rebuilt.chunks(WRITE_BATCH) {
            let changed = store.replace_body_text(part)?;
            if !changed.is_empty() {
                bus.emit(CoreEvent::ThreadsChanged(changed));
            }
            std::thread::sleep(PAUSE);
        }
    }
    store.kv_set(DONE_KEY, "1")
}
