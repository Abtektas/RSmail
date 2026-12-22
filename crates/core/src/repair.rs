//! One-time repair of list snippets that were stored with markup in them.
//!
//! The stored snippet is only the start of the body, often of a whole HTML
//! document, so it is built again from the raw message.

use crate::blobs::BlobStore;
use crate::events::{CoreEvent, EventBus};
use crate::store::{Store, snippet};
use crate::{Result, mime};

/// `kv` key set once every stored snippet was looked at.
const DONE_KEY: &str = "snippets_rebuilt";
/// Messages read per write transaction.
const BATCH: u32 = 200;

/// Rebuilds each stored snippet that may hold HTML or entities. Does nothing
/// after it ran to the end once; a run that was cut off starts over.
pub fn rebuild_snippets(store: &mut Store, blobs: &BlobStore, bus: &EventBus) -> Result<()> {
    if store.kv_get(DONE_KEY)?.is_some() {
        return Ok(());
    }
    let mut after_id = 0;
    loop {
        let rows = store.markup_snippet_blobs(after_id, BATCH)?;
        let Some((last, _)) = rows.last() else {
            break;
        };
        after_id = *last;
        let rebuilt: Vec<_> = rows
            .into_iter()
            .filter_map(|(id, hash)| {
                // A missing or damaged blob keeps its old snippet.
                let raw = blobs.get(&hash).ok()?;
                let text = mime::parse(&raw).text?;
                Some((id, hash, snippet(&text)))
            })
            .collect();
        let changed = store.replace_snippets(&rebuilt)?;
        if !changed.is_empty() {
            bus.emit(CoreEvent::ThreadsChanged(changed));
        }
    }
    store.kv_set(DONE_KEY, "1")
}
