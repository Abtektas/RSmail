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

/// Folds one character the way the index ends up comparing it: Turkish
/// lowercasing (see [`normalize`]), then the diacritic stripping of the
/// `unicode61 remove_diacritics 2` tokenizer. One char in, one char out, so
/// positions map back to the original text.
fn fold_char(c: char) -> char {
    let c = match c {
        'İ' | 'I' | 'ı' => 'i',
        c => {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) => x,
                _ => c,
            }
        }
    };
    // Only canonical decompositions count: SQLite keeps `ø`, `æ`, `ß`.
    let mut base = c;
    unicode_normalization::char::decompose_canonical(c, |d| {
        if base == c {
            base = d;
        }
    });
    base
}

/// Tokens as the index sees them: runs of letters and digits, folded.
/// Returns `(byte_start, byte_end, folded)` over the original text.
fn tokens(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() {
            cur.get_or_insert_with(|| (i, String::new()))
                .1
                .push(fold_char(c));
        } else if let Some((start, t)) = cur.take() {
            out.push((start, i, t));
        }
    }
    if let Some((start, t)) = cur {
        out.push((start, text.len(), t));
    }
    out
}

fn words(text: &str) -> Vec<String> {
    tokens(text).into_iter().map(|t| t.2).collect()
}

/// Gmail operators that only Gmail's own search understands.
const SERVER_OPS: &[&str] = &[
    "label",
    "in",
    "is",
    "older_than",
    "newer_than",
    "after",
    "before",
    "older",
    "newer",
    "cc",
    "bcc",
    "filename",
    "larger",
    "smaller",
    "size",
    "category",
    "list",
    "deliveredto",
    "rfc822msgid",
    "around",
    "has",
];

/// Where a local search looks. Gmail's own search leaves out Spam and Trash
/// too, unless the query asks for them with `in:`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Place {
    /// Everything but Spam and Trash.
    #[default]
    Mail,
    Spam,
    Trash,
    Anywhere,
}

/// A parsed search box query. Every term is folded (see `fold_char`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub words: Vec<String>,
    pub phrases: Vec<Vec<String>>,
    /// Each value's tokens joined by one space.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Vec<String>,
    pub has_attachment: bool,
    /// From `is:unread`.
    pub unread: bool,
    /// From `is:starred`.
    pub starred: bool,
    /// From `in:spam`, `in:trash` or `in:anywhere`.
    pub place: Place,
    /// Contains an operator only Gmail understands: skip local search.
    pub server_only: bool,
}

/// A run of text, marked when it matched the query.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Segment {
    pub text: String,
    pub hit: bool,
}

/// Splits on whitespace, keeping `"quoted text"` together.
fn split_query(q: &str) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in q.chars() {
        match c {
            '"' => {
                if !cur.is_empty() || quoted {
                    out.push((quoted, std::mem::take(&mut cur)));
                }
                quoted = !quoted;
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push((false, std::mem::take(&mut cur)));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push((quoted, cur));
    }
    out
}

pub fn parse_query(q: &str) -> Query {
    let mut out = Query::default();
    for (quoted, tok) in split_query(q) {
        if quoted {
            let w = words(&tok);
            match w.len() {
                0 => {}
                1 => out.words.extend(w),
                _ => out.phrases.push(w),
            }
            continue;
        }
        let op = tok.split_once(':').filter(|(op, val)| {
            !val.is_empty()
                && !op.is_empty()
                && op.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
        });
        match op.map(|(op, val)| (op.to_ascii_lowercase(), val)) {
            Some((op, val)) if op == "from" || op == "to" || op == "subject" => {
                let v = words(val).join(" ");
                if !v.is_empty() {
                    match op.as_str() {
                        "from" => out.from.push(v),
                        "to" => out.to.push(v),
                        _ => out.subject.push(v),
                    }
                }
            }
            Some((op, val)) if op == "has" && val.eq_ignore_ascii_case("attachment") => {
                out.has_attachment = true
            }
            Some((op, val)) if op == "is" && val.eq_ignore_ascii_case("unread") => {
                out.unread = true
            }
            Some((op, val)) if op == "is" && val.eq_ignore_ascii_case("starred") => {
                out.starred = true
            }
            Some((op, val)) if op == "in" && place(val).is_some() => {
                out.place = place(val).unwrap_or_default()
            }
            Some((op, _)) if SERVER_OPS.contains(&op.as_str()) => out.server_only = true,
            _ => out.words.extend(words(&tok)),
        }
    }
    out
}

fn place(name: &str) -> Option<Place> {
    match name.to_ascii_lowercase().as_str() {
        "spam" => Some(Place::Spam),
        "trash" => Some(Place::Trash),
        "anywhere" => Some(Place::Anywhere),
        _ => None,
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
            && self.phrases.is_empty()
            && self.from.is_empty()
            && self.to.is_empty()
            && self.subject.is_empty()
            && !self.has_attachment
            && !self.unread
            && !self.starred
            && matches!(self.place, Place::Mail | Place::Anywhere)
            && !self.server_only
    }

    /// The FTS5 expression; `None` when the query has no text terms.
    /// Every term is a quoted phrase, so nothing is read as FTS syntax.
    pub fn fts(&self) -> Option<String> {
        let mut parts: Vec<String> = self.words.iter().map(|w| quote(w)).collect();
        parts.extend(self.phrases.iter().map(|p| quote(&p.join(" "))));
        for (col, vals) in [
            ("from_addr", &self.from),
            ("to_addrs", &self.to),
            ("subject", &self.subject),
        ] {
            parts.extend(vals.iter().map(|v| format!("{col} : {}", quote(v))));
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// Every term sequence that [`highlight`] marks.
    fn sequences(&self) -> Vec<Vec<&str>> {
        let mut seqs: Vec<Vec<&str>> = self.words.iter().map(|w| vec![w.as_str()]).collect();
        seqs.extend(
            self.phrases
                .iter()
                .map(|p| p.iter().map(String::as_str).collect()),
        );
        for v in self.from.iter().chain(&self.to).chain(&self.subject) {
            seqs.push(v.split(' ').collect());
        }
        seqs
    }
}

/// Splits `text` into marked and unmarked runs. Whole tokens are compared
/// after folding, like the index does; the runs are slices of the original
/// text, so joining them gives `text` back.
pub fn highlight(text: &str, q: &Query) -> Vec<Segment> {
    let toks = tokens(text);
    let seqs = q.sequences();
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for i in 0..toks.len() {
        for seq in &seqs {
            let n = seq.len();
            if n > 0
                && i + n <= toks.len()
                && toks[i..i + n].iter().zip(seq).all(|(t, w)| t.2 == *w)
            {
                let (start, end) = (toks[i].0, toks[i + n - 1].1);
                match marks.last_mut() {
                    Some(last) if start <= last.1 => last.1 = last.1.max(end),
                    _ => marks.push((start, end)),
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut pos = 0;
    for (start, end) in marks {
        if start > pos {
            out.push(Segment {
                text: text[pos..start].to_owned(),
                hit: false,
            });
        }
        out.push(Segment {
            text: text[start..end].to_owned(),
            hit: true,
        });
        pos = end;
    }
    if pos < text.len() || out.is_empty() {
        out.push(Segment {
            text: text[pos..].to_owned(),
            hit: false,
        });
    }
    out
}

/// One search result: the best-ranked message of a thread.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SearchHit {
    pub thrid: u64,
    pub gm_msgid: u64,
    pub from: crate::store::Sender,
    pub date: i64,
    pub subject: Vec<Segment>,
    pub snippet: Vec<Segment>,
    pub has_attachments: bool,
}
