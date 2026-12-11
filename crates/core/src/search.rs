//! Turkish-aware text normalisation for full-text search.
//!
//! SQLite's `unicode61` tokenizer folds `I` to `i`, which is wrong for
//! Turkish (`I` is the capital of `ı`), and leaves `ı` and `i` apart. We
//! lowercase with Turkish rules and then fold `ı` to `i`, on both the indexed
//! text and the query, so `ISTANBUL`, `İstanbul` and `istanbul` all meet.
//! The tokenizer then strips the remaining diacritics (`ş` to `s` and so on).

/// Normalises text for indexing and for queries.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'İ' | 'I' | 'ı' => out.push('i'),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Turns free user text into an FTS5 query: every word becomes a quoted
/// phrase, so FTS operators and syntax characters are matched literally.
pub(crate) fn fts_query(q: &str) -> Option<String> {
    let terms: Vec<String> = normalize(q)
        .split_whitespace()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}
