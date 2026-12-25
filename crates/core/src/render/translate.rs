//! Translates the text of a sanitised document and leaves its markup alone.
//!
//! Every tag of the mail is copied byte for byte; only the text between tags
//! is replaced, always escaped. So links stay as they are and an answer of
//! the translator can never become markup.
//!
//! The document is cut into blocks at paragraphs, cells and line breaks. A
//! block without links is sent as plain text. One with links is sent with
//! numbered tags (`<x1>…</x1>`). If they do not come back exactly, the block
//! is sent again as plain text and its links are listed under it. Formatting
//! inside a block is that of its longest piece of text.

use super::escape;
use crate::translate::{Outcome, Stopped};
use crate::{CoreError, Result};
use reqwest::Url;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Translations by source text. The text sent for a block with links has the
/// numbered tags in it.
pub type Texts = BTreeMap<String, String>;

/// Translates a list of texts; the answer has the same length and order.
pub type Translate<'a> = dyn FnMut(&[String]) -> Result<Outcome<Vec<String>>> + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Tag(&'a str),
    Text(&'a str),
    /// A line break in preformatted text that ends a block.
    Break(&'a str),
}

impl<'a> Token<'a> {
    pub(super) fn raw(self) -> &'a str {
        match self {
            Token::Tag(s) | Token::Text(s) | Token::Break(s) => s,
        }
    }
}

/// Elements that end a block. Everything else the sanitiser lets through is
/// part of a line of text.
const BLOCK_TAGS: [&str; 41] = [
    "article",
    "aside",
    "blockquote",
    "br",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "nav",
    "ol",
    "p",
    "pre",
    "rp",
    "rt",
    "rtc",
    "summary",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The name of a tag and whether it is an end tag.
pub(super) fn tag_name(tag: &str) -> (&str, bool) {
    let inner = tag.trim_start_matches('<');
    let (inner, end) = match inner.strip_prefix('/') {
        Some(rest) => (rest, true),
        None => (inner, false),
    };
    let len = inner
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inner.len());
    (&inner[..len], end)
}

/// Cuts sanitised HTML into tags and text. The serialiser escapes `<` and
/// `>` in text and in attributes, so each one here belongs to a tag.
pub(super) fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = html;
    // Depth of `pre`, and the length of its current line so far.
    let (mut pre, mut line) = (0usize, 0usize);
    while !rest.is_empty() {
        if rest.starts_with('<') {
            let end = rest.find('>').map_or(rest.len(), |e| e + 1);
            let (tag, after) = rest.split_at(end);
            match tag_name(tag) {
                ("pre", false) => (pre, line) = (pre + 1, 0),
                ("pre", true) => pre = pre.saturating_sub(1),
                ("br", _) => line = 0,
                _ => {}
            }
            out.push(Token::Tag(tag));
            rest = after;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let (text, after) = rest.split_at(end);
            if pre == 0 {
                out.push(Token::Text(text));
            } else {
                lines(text, after, &mut line, &mut out);
            }
            rest = after;
        }
    }
    out
}

/// A line this long was probably wrapped by the sender's mail program.
const WRAPPED: usize = 55;

/// Cuts preformatted text at its line breaks, but keeps the lines of a
/// wrapped paragraph together: half sentences translate badly.
fn lines<'a>(text: &'a str, after: &str, line: &mut usize, out: &mut Vec<Token<'a>>) {
    let mut start = 0;
    for (i, _) in text.match_indices('\n') {
        let length = *line
            + text[start..i]
                .rsplit('\n')
                .next()
                .unwrap_or("")
                .chars()
                .count();
        *line = 0;
        let next = &text[i + 1..];
        let goes_on = match next.chars().next() {
            Some(c) => c.is_alphanumeric() || matches!(c, '(' | '"' | '“' | '«'),
            None => after.starts_with("<a "),
        };
        if length >= WRAPPED && goes_on {
            continue;
        }
        if start < i {
            out.push(Token::Text(&text[start..i]));
        }
        out.push(Token::Break(&text[i..=i]));
        start = i + 1;
    }
    if start < text.len() {
        out.push(Token::Text(&text[start..]));
    }
    *line += text.rsplit('\n').next().unwrap_or("").chars().count();
}

/// A link inside a block: the tokens from `<a …>` to `</a>`.
#[derive(Debug, Clone)]
struct Link {
    tokens: Range<usize>,
    text: String,
}

impl Link {
    /// An address or a number stays as it is, whatever the translator says.
    fn is_fixed(&self) -> bool {
        !translatable(&self.text)
    }

    /// Where it leads: the host of a web address or the recipients of a mail
    /// link.
    fn place(&self, tokens: &[Token]) -> Option<String> {
        let href = attribute(tokens[self.tokens.start].raw(), "href")?;
        let url = Url::parse(&unescape(href)).ok()?;
        match url.scheme() {
            "mailto" => Some(url.path().to_owned()),
            _ => url.host_str().map(str::to_owned),
        }
    }
}

/// What the style sheets of a mail may hide: `.class`, `#id` or `tag`, and
/// `*` for a selector that is not one of these. In lower case.
#[derive(Debug, Default)]
struct Hiding(BTreeSet<String>);

impl Hiding {
    fn new(styles: &str) -> Hiding {
        let css = without_comments(&styles.to_ascii_lowercase());
        let mut out = BTreeSet::new();
        // In `@media … { a { … } }` the last `{` before a `}` is the rule's.
        for (selectors, rule) in css.split('}').filter_map(|r| r.rsplit_once('{')) {
            if !hides(rule) {
                continue;
            }
            let selectors = selectors.rsplit(['{', ';']).next().unwrap_or("");
            for selector in selectors.split(',') {
                let last = selector
                    .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
                    .rfind(|s| !s.is_empty());
                out.extend(last.map(subject));
            }
        }
        Hiding(out)
    }

    /// Whether the element of this start tag may be hidden.
    fn covers(&self, tag: &str) -> bool {
        if attribute(tag, "style")
            .is_some_and(|s| hides(&without_comments(&unescape(s).to_ascii_lowercase())))
        {
            return true;
        }
        let has = |mark: &str, name: &str| {
            self.0
                .contains(&format!("{mark}{name}").to_ascii_lowercase())
        };
        !self.0.is_empty()
            && (has("", "*")
                || has("", tag_name(tag).0)
                || attribute(tag, "id").is_some_and(|id| has("#", id.trim()))
                || attribute(tag, "class")
                    .is_some_and(|c| c.split_whitespace().any(|c| has(".", c))))
    }
}

/// The first class, id or else tag that `selector` (`p.a:hover`) asks for.
pub(super) fn subject(selector: &str) -> String {
    let end = |s: &str| {
        s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_')))
            .unwrap_or(s.len())
    };
    let tag = &selector[..end(selector)];
    let rest = &selector[tag.len()..];
    if let Some(name) = rest.strip_prefix(['.', '#']) {
        return rest[..1 + end(name)].to_owned();
    }
    if tag.is_empty() {
        return "*".to_owned();
    }
    tag.to_owned()
}

/// The value of an attribute, escaped. The serialiser writes ` name="value"`
/// and escapes quotes in values. One by one, because a value can look like
/// the start of another attribute.
pub(super) fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, mut rest) = tag.split_once(' ')?;
    loop {
        let (this, after) = rest.split_once("=\"")?;
        let (value, after) = after.split_once('"')?;
        if this.trim_start() == name {
            return Some(value);
        }
        rest = after;
    }
}

pub(super) fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, after)| after);
    }
    out + rest
}

/// Whether declarations in lower case hide an element or its text by one of
/// the usual ways. A colour like the background is not seen.
fn hides(css: &str) -> bool {
    let css: String = css.chars().filter(|c| !c.is_whitespace()).collect();
    let up_to = |property: &str, most: f32| {
        css.match_indices(property).any(|(i, _)| {
            let value = &css[i + property.len()..];
            let end = value.find(|c: char| !c.is_ascii_digit() && c != '.');
            let (number, unit) = value.split_at(end.unwrap_or(value.len()));
            // `1em` is no small text.
            number
                .parse::<f32>()
                .is_ok_and(|n| n == 0.0 || n <= most && unit.starts_with("px"))
        })
    };
    css.contains("display:none")
        || css.contains("visibility:hidden")
        || css.contains("visibility:collapse")
        || up_to("opacity:", 0.0)
        || up_to("font-size:", 1.0)
        || up_to("font:", 1.0)
        || up_to("max-height:", 0.0)
        || up_to("max-width:", 0.0)
}

/// A run of text and inline tags between two block boundaries.
#[derive(Debug)]
struct Block {
    tokens: Range<usize>,
    /// Links with text. Those around an image need no translation.
    links: Vec<Link>,
}

/// Cuts at [`BLOCK_TAGS`] and at inline elements that may be hidden: a block
/// is shown in one of its texts, so it must not mix hidden and visible ones.
fn blocks(tokens: &[Token], hiding: &Hiding) -> Vec<Block> {
    let mut out = Vec::new();
    let mut start = 0;
    // For each open inline element, whether it may be hidden.
    let mut open = Vec::new();
    for i in 0..=tokens.len() {
        let ends = match tokens.get(i) {
            None | Some(Token::Break(_)) => true,
            Some(Token::Tag(t)) => match tag_name(t) {
                (name, _) if BLOCK_TAGS.contains(&name) => true,
                ("img" | "wbr" | "area", _) => false,
                (_, true) => open.pop().unwrap_or(false),
                (_, false) => {
                    open.push(hiding.covers(t));
                    open.last() == Some(&true)
                }
            },
            Some(Token::Text(_)) => false,
        };
        if ends {
            split_at_open_links(tokens, start..i, &mut out);
            start = i + 1;
        }
    }
    out
}

/// A link can also contain whole blocks. A link tag without its partner in
/// `range` is therefore a block boundary itself.
fn split_at_open_links(tokens: &[Token], range: Range<usize>, out: &mut Vec<Block>) {
    let mut links = Vec::new();
    let mut lone = Vec::new();
    let mut open: Option<usize> = None;
    for i in range.clone() {
        let Token::Tag(tag) = tokens[i] else { continue };
        match tag_name(tag) {
            ("a", false) => lone.extend(open.replace(i)),
            ("a", true) => match open.take() {
                Some(start) => links.push(start..i + 1),
                None => lone.push(i),
            },
            _ => {}
        }
    }
    lone.extend(open);
    lone.push(range.end);
    let mut start = range.start;
    for end in lone {
        if start < end {
            out.push(Block {
                tokens: start..end,
                links: links
                    .iter()
                    .filter(|l| start <= l.start && l.end <= end)
                    .map(|l| Link {
                        tokens: l.clone(),
                        text: text_of(tokens, l.clone()).trim().to_owned(),
                    })
                    .filter(|l| !l.text.is_empty())
                    .collect(),
            });
        }
        start = end + 1;
    }
}

pub(super) fn unescape(s: &str) -> String {
    s.replace("&nbsp;", "\u{a0}")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// The text of some tokens on one line, as it is sent.
fn text_of(tokens: &[Token], range: Range<usize>) -> String {
    let mut out = String::new();
    for token in &tokens[range] {
        if let Token::Text(t) = token {
            push_text(&mut out, &unescape(t));
        }
    }
    out
}

fn push_text(out: &mut String, text: &str) {
    for c in text.chars() {
        if !c.is_whitespace() && !c.is_control() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
}

fn has_letters(s: &str) -> bool {
    s.chars().any(char::is_alphabetic)
}

pub(super) fn is_address(word: &str) -> bool {
    word.contains("://") || word.contains('@') || word.starts_with("www.")
}

/// Whether there is a word that is not an address.
fn translatable(s: &str) -> bool {
    s.split_whitespace()
        .any(|w| has_letters(w) && !is_address(w))
}

/// Quote marks and bullets in front of a text are not sent.
fn is_marker(c: char) -> bool {
    c.is_whitespace() || matches!(c, '>' | '-' | '*' | '•' | '·')
}

/// Whether `s` has something that could be read as one of our tags.
fn has_numbered_tag(s: &str) -> bool {
    s.match_indices('<').any(|(i, _)| {
        let rest = s[i + 1..].trim_start();
        let rest = rest.strip_prefix('/').unwrap_or(rest).trim_start();
        rest.strip_prefix(['x', 'X'])
            .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_numeric()))
    })
}

/// Splits an answer into the text around and inside `n` links: outside,
/// link 1, outside, link 2, …, outside. `None` unless every tag is there
/// once, in order, not nested, around some text, and nothing else looks like
/// a tag.
fn split_tagged(answer: &str, n: usize) -> Option<Vec<&str>> {
    let mut out = Vec::with_capacity(2 * n + 1);
    let mut rest = answer;
    for k in 1..=n {
        let (outside, after) = rest.split_once(&format!("<x{k}>"))?;
        let (inside, after) = after.split_once(&format!("</x{k}>"))?;
        if inside.trim().is_empty() {
            return None;
        }
        out.extend([outside, inside]);
        rest = after;
    }
    out.push(rest);
    out.iter().all(|s| !has_numbered_tag(s)).then_some(out)
}

/// A text to translate and the tokens that show it.
#[derive(Debug)]
struct Plain {
    source: String,
    slots: Vec<usize>,
}

/// A block with text around its links.
#[derive(Debug)]
struct Tagged {
    tokens: Range<usize>,
    links: Vec<Link>,
    source: String,
    /// The same text without tags, for when they do not come back.
    plain: Plain,
}

/// The text tokens of `range`, without those of `links`, which are in order.
fn slots(tokens: &[Token], range: Range<usize>, links: &[Link]) -> Vec<usize> {
    range
        .filter(|i| matches!(tokens[*i], Token::Text(_)))
        .filter(|i| {
            let next = links.partition_point(|l| l.tokens.end <= *i);
            links.get(next).is_none_or(|l| !l.tokens.contains(i))
        })
        .collect()
}

fn plain(source: &str, slots: Vec<usize>) -> Plain {
    Plain {
        source: source.trim_start_matches(is_marker).trim_end().to_owned(),
        slots,
    }
}

fn plan(tokens: &[Token], hiding: &Hiding) -> (Vec<Plain>, Vec<Tagged>) {
    let (mut plains, mut tagged) = (Vec::new(), Vec::new());
    for block in blocks(tokens, hiding) {
        let around = slots(tokens, block.tokens.clone(), &block.links);
        let outside: String = around
            .iter()
            .map(|i| text_of(tokens, *i..*i + 1) + " ")
            .collect();
        if !translatable(&outside) {
            // Only links, as in a menu: each one is a text of its own.
            plains.extend(
                block
                    .links
                    .iter()
                    .filter(|l| !l.is_fixed())
                    .map(|l| plain(&l.text, slots(tokens, l.tokens.clone(), &[]))),
            );
            continue;
        }
        let whole = plain(&text_of(tokens, block.tokens.clone()), around);
        if block.links.is_empty() {
            plains.push(whole);
            continue;
        }
        let mut source = String::new();
        let mut at = block.tokens.start;
        for (k, link) in block.links.iter().enumerate() {
            push_text(&mut source, &text_of(tokens, at..link.tokens.start));
            // Space inside a link still separates it from the words around.
            let raw = text_of(tokens, link.tokens.clone());
            if raw.starts_with(' ') {
                push_text(&mut source, " ");
            }
            source.push_str(&format!("<x{0}>{1}</x{0}>", k + 1, link.text));
            if raw.ends_with(' ') {
                source.push(' ');
            }
            at = link.tokens.end;
        }
        push_text(&mut source, &text_of(tokens, at..block.tokens.end));
        tagged.push(Tagged {
            source: source.trim_start_matches(is_marker).trim_end().to_owned(),
            tokens: block.tokens,
            links: block.links,
            plain: whole,
        });
    }
    (plains, tagged)
}

/// Asks for every text of `wanted` that `known` does not have yet.
fn fetch<'a>(
    wanted: impl Iterator<Item = &'a String>,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Option<Stopped>> {
    let missing: Vec<String> = wanted
        .filter(|s| !known.contains_key(*s))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .cloned()
        .collect();
    if missing.is_empty() {
        return Ok(None);
    }
    match translate(&missing)? {
        Outcome::Stopped(why) => Ok(Some(why)),
        Outcome::Done(answers) if answers.len() == missing.len() => {
            known.extend(missing.into_iter().zip(answers));
            Ok(None)
        }
        Outcome::Done(_) => Err(CoreError::Translate),
    }
}

/// Where the quoted history starts; see `fold_quotes`.
const FOLD: &str = "<details class=\"q\"";

/// [`translated`] without the folded history, which stays as it is. With
/// `quotes` the history is translated too, and shown open. `styles` is the
/// text of the mail's style sheets.
pub(super) fn translated_body(
    html: &str,
    styles: &str,
    quotes: bool,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Outcome<String>> {
    let hiding = Hiding::new(styles);
    if quotes {
        let open = html.replacen(FOLD, "<details open=\"\" class=\"q\"", 1);
        return translated(&open, &hiding, known, translate);
    }
    let (new, history) = html.split_at(html.find(FOLD).unwrap_or(html.len()));
    Ok(match translated(new, &hiding, known, translate)? {
        Outcome::Done(new) => Outcome::Done(new + history),
        stopped => stopped,
    })
}

/// One line of text, such as a subject.
pub(super) fn translated_line(
    line: &str,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Outcome<String>> {
    let line = line.trim().to_owned();
    if !translatable(&line) {
        return Ok(Outcome::Done(line));
    }
    if let Some(why) = fetch(std::iter::once(&line), known, translate)? {
        return Ok(Outcome::Stopped(why));
    }
    let answer = known[&line].trim();
    let answer = if answer.is_empty() { &line } else { answer };
    Ok(Outcome::Done(answer.to_owned()))
}

/// `html` with its text translated. `html` must come from the sanitiser.
/// Texts in `known` are not asked for again; new ones are added to it.
fn translated(
    html: &str,
    hiding: &Hiding,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Outcome<String>> {
    let tokens = tokens(html);
    let (plains, tagged) = plan(&tokens, hiding);
    // A mail that writes our tags itself could move text into its links.
    let (forged, tagged): (Vec<_>, Vec<_>) = tagged
        .into_iter()
        .partition(|t| has_numbered_tag(&t.plain.source));

    let wanted = plains.iter().map(|p| &p.source);
    let wanted = wanted.chain(tagged.iter().map(|t| &t.source));
    let wanted = wanted.chain(forged.iter().map(|t| &t.plain.source));
    if let Some(why) = fetch(wanted, known, translate)? {
        return Ok(Outcome::Stopped(why));
    }

    let mut out: Vec<String> = tokens.iter().map(|t| t.raw().to_owned()).collect();
    let mut again = forged;
    for block in tagged {
        match split_tagged(&known[&block.source], block.links.len()) {
            Some(texts) => insert_tagged(&tokens, &block, &texts, &mut out),
            None => again.push(block),
        }
    }
    if let Some(why) = fetch(again.iter().map(|t| &t.plain.source), known, translate)? {
        return Ok(Outcome::Stopped(why));
    }
    for p in plains.iter().chain(again.iter().map(|t| &t.plain)) {
        // Nothing is lost if the translator has no answer.
        let answer = Some(known[&p.source].trim()).filter(|a| !a.is_empty());
        let (lead, trail) = edges(&tokens, &p.slots);
        let text = format!("{lead}{}{trail}", answer.unwrap_or(&p.source));
        put(&tokens, &p.slots, &text, &mut out);
    }
    // After the texts, because a list goes behind the last one of its block.
    for block in &again {
        list_links(block, &mut out);
    }
    Ok(Outcome::Done(out.concat()))
}

/// Shows `text` in place of the texts of `slots`: in the longest one, so it
/// looks like most of the block. `false` when there is no slot.
fn put(tokens: &[Token], slots: &[usize], text: &str, out: &mut [String]) -> bool {
    let length = |i: &usize| unescape(tokens[*i].raw()).trim().chars().count();
    // The first of the longest ones.
    let Some(main) = slots.iter().copied().rev().max_by_key(length) else {
        return false;
    };
    for i in slots {
        out[*i].clear();
    }
    out[main] = escape(text);
    true
}

/// What stands before and after the text of `slots` and was not sent: spaces,
/// and in front also quote marks and bullets.
fn edges(tokens: &[Token], slots: &[usize]) -> (String, String) {
    let whole: String = slots.iter().map(|i| unescape(tokens[*i].raw())).collect();
    let lead = whole.len() - whole.trim_start_matches(is_marker).len();
    let trail = whole.trim_end().len().max(lead);
    (whole[..lead].to_owned(), whole[trail..].to_owned())
}

/// Shows the parts of [`split_tagged`] around and inside the links. The
/// spaces next to a link come from the answer, not from the mail: a word
/// ending can now follow a link that a space followed before.
fn insert_tagged(tokens: &[Token], block: &Tagged, texts: &[&str], out: &mut [String]) {
    let n = block.links.len();
    for (k, link) in block.links.iter().enumerate() {
        if !link.is_fixed() {
            let slots = slots(tokens, link.tokens.clone(), &[]);
            let text = texts[2 * k + 1].trim();
            put(tokens, &slots, text, out);
            // The right tags can hold the wrong words, so the reader sees
            // where the link leads.
            if let Some(place) = link.place(tokens)
                && !text.contains(&place)
            {
                out[link.tokens.end - 1].push_str(&format!(" ({})", escape(&place)));
            }
        }
    }
    for k in 0..=n {
        let start = match k {
            0 => block.tokens.start,
            _ => block.links[k - 1].tokens.end,
        };
        let end = match block.links.get(k) {
            Some(next) => next.tokens.start,
            None => block.tokens.end,
        };
        let slots = slots(tokens, start..end, &[]);
        let (lead, trail) = edges(tokens, &slots);
        let mut text = texts[2 * k].to_owned();
        if k == 0 {
            text = lead + text.trim_start();
        }
        if k == n {
            text = text.trim_end().to_owned() + &trail;
        }
        if !put(tokens, &slots, &text, out) {
            // No text was here before. The token before is the `</a>` of a
            // link, or what the block starts after.
            match start.checked_sub(1) {
                Some(before) => out[before].push_str(&escape(&text)),
                None => out[0].insert_str(0, &escape(&text)),
            }
        }
    }
}

/// Moves the links of a block, unchanged, to lines of their own under it.
fn list_links(block: &Tagged, out: &mut [String]) {
    let mut list = String::new();
    for link in &block.links {
        list.push_str("<br>");
        for token in &mut out[link.tokens.clone()] {
            list.push_str(&std::mem::take(token));
        }
    }
    out[block.tokens.end - 1].push_str(&list);
}

/// The text of a body as the reader sees it, for finding its language:
/// without addresses, and without quoted history if there is enough else.
pub(super) fn reading_text(html: &str) -> String {
    let tokens = tokens(html);
    let words = |tokens: &[Token], quotes: bool| {
        let mut out = String::new();
        for block in blocks(tokens, &Hiding::default()) {
            let text = text_of(tokens, block.tokens);
            if !quotes && text.trim_start().starts_with('>') {
                continue;
            }
            for word in text.split_whitespace().filter(|w| !is_address(w)) {
                out.push_str(word);
                out.push(' ');
            }
        }
        out
    };
    let fold = tokens
        .iter()
        .position(|t| t.raw().starts_with(FOLD))
        .unwrap_or(tokens.len());
    let new = words(&tokens[..fold], false);
    if new.chars().filter(|c| c.is_alphabetic()).count() >= 20 {
        new
    } else {
        words(&tokens, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Translates by upper-casing everything but our tags, which it changes
    /// with `tags`. Returns the document and the texts it was asked for.
    fn run(html: &str, tags: impl Fn(String) -> String) -> (String, Vec<Vec<String>>) {
        styled("", html, tags)
    }

    fn styled(
        css: &str,
        html: &str,
        tags: impl Fn(String) -> String,
    ) -> (String, Vec<Vec<String>>) {
        let mut asked = Vec::new();
        let mut translate = |texts: &[String]| {
            asked.push(texts.to_vec());
            let upper = texts.iter().map(|t| {
                let tagged = t.contains("<x1>");
                let t = t.to_uppercase().replace("<X", "<x").replace("</X", "</x");
                if tagged { tags(t) } else { t }
            });
            Ok(Outcome::Done(upper.collect()))
        };
        let out = translated(html, &Hiding::new(css), &mut Texts::new(), &mut translate).unwrap();
        let Outcome::Done(out) = out else {
            panic!("stopped")
        };
        (out, asked)
    }

    fn same(html: &str) -> String {
        run(html, |t| t).0
    }

    #[test]
    fn text_is_replaced_in_place() {
        assert_eq!(
            same("<div>one</div><p style=\"a\">two &amp; three<br>four</p>"),
            "<div>ONE</div><p style=\"a\">TWO &amp; THREE<br>FOUR</p>"
        );
        // The colour of the text stays; the block looks like its longest part.
        assert_eq!(
            same("<td><span style=\"color:white\">pay <b>now</b> please dear</span></td>"),
            "<td><span style=\"color:white\"><b></b>PAY NOW PLEASE DEAR</span></td>"
        );
        // Nothing to translate: not touched and not asked for.
        let html = "<p>&nbsp;</p><p>42 €</p><summary>•••</summary><p>a@b.example</p>";
        assert_eq!(run(html, |t| t), (html.to_owned(), vec![]));
    }

    #[test]
    fn links_are_sent_with_numbered_tags() {
        let html = "<p>- see <a href=\"https://a.example/\">this <b>page</b></a>, or <a href=\"https://b.example/\">that</a></p>";
        let (out, asked) = run(html, |t| t);
        assert_eq!(asked, [["see <x1>this page</x1>, or <x2>that</x2>"]]);
        assert_eq!(
            out,
            "<p>- SEE <a href=\"https://a.example/\">THIS PAGE<b></b></a> (a.example), OR <a href=\"https://b.example/\">THAT</a> (b.example)</p>"
        );
    }

    #[test]
    fn a_translated_link_says_where_it_leads() {
        let html = "<p>write <a href=\"mailto:a@b.example?subject=x\">to us</a> or <a href=\"https://u@c.example:8080/?a=1&amp;b\">look</a></p>";
        let out = same(html);
        assert!(out.contains("TO US</a> (a@b.example)"), "{out}");
        assert!(out.contains("LOOK</a> (c.example)"), "{out}");
        let html = "<p>see <a title=\" href=\" href=\"https://a.example/\">this</a> now</p>";
        assert!(same(html).contains("THIS</a> (a.example)"));
    }

    #[test]
    fn a_subject_is_translated_and_kept() {
        let mut asked = 0;
        let mut known = Texts::new();
        for _ in 0..2 {
            let line = translated_line(" Hei <b> ", &mut known, &mut |texts| {
                asked += 1;
                Ok(Outcome::Done(
                    texts.iter().map(|t| t.to_uppercase()).collect(),
                ))
            });
            assert_eq!(line.unwrap(), Outcome::Done("HEI <B>".into()));
        }
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_menu_needs_no_tags() {
        let html = "<p><a href=\"https://a.example/\">Home</a> | <a href=\"https://b.example/\">Shop</a></p>";
        let (out, asked) = run(html, |t| t);
        assert_eq!(asked, [["Home", "Shop"]]);
        assert_eq!(out, html.replace("Home", "HOME").replace("Shop", "SHOP"));
    }

    #[test]
    fn addresses_are_never_changed() {
        let html = "<p>go to <a href=\"https://a.example/x\">https://a.example/x</a> now</p>";
        assert_eq!(
            same(html),
            html.replace("go to", "GO TO").replace("now", "NOW")
        );
    }

    #[test]
    fn the_answer_decides_the_spaces_next_to_a_link() {
        let html = "<p>open <a href=\"https://a.example/\">the page</a> now</p>";
        assert_eq!(
            run(html, |_| "<x1>sayfa</x1>'yı aç".into()).0,
            "<p><a href=\"https://a.example/\">sayfa</a> (a.example)'yı aç</p>"
        );
        let html = "<p><a href=\"https://a.example/\">one</a><a href=\"https://b.example/\">two</a> end</p>";
        assert_eq!(
            run(html, |_| "Ah, <x1>bir</x1> ve <x2>iki</x2> son".into()).0,
            "<p>Ah, <a href=\"https://a.example/\">bir</a> (a.example) ve <a href=\"https://b.example/\">iki</a> (b.example) son</p>"
        );
    }

    #[test]
    fn wrong_tags_give_plain_text_and_a_list_of_links() {
        let html = "<p>see <a href=\"https://a.example/\">this</a> or <a href=\"https://b.example/\">that</a> page</p><p>end</p>";
        for answer in [
            "SEE THIS",
            "<x1>A</x1>",
            "<x2>B</x2> <x1>A</x1>",
            "<x1>A <x2>B</x2></x1>",
            "<x1>A</x1> <x2>B</x2> <x3>C</x3>",
            "<x1>A</x1> <x1>A</x1> <x2>B</x2>",
            "<x1>A</x2> <x2>B</x1>",
            "<x1></x1> <x2>B</x2>",
            "<x1>A</x1> <x2>B</x2> </ X 2>",
            "<x1>A</x1 > <x2>B</x2>",
        ] {
            let (out, asked) = run(html, |_| answer.into());
            assert_eq!(asked[1], ["see this or that page"], "{answer}");
            assert_eq!(
                out,
                "<p>SEE THIS OR THAT PAGE<br><a href=\"https://a.example/\">this</a><br><a href=\"https://b.example/\">that</a></p><p>END</p>",
                "{answer}"
            );
        }
    }

    #[test]
    fn tags_written_by_the_mail_are_not_ours() {
        let html =
            "<p>free &lt;x1&gt;bank&lt;/x1&gt; <a href=\"https://a.example/\">evil</a> text</p>";
        let (out, asked) = run(html, |t| t);
        assert_eq!(asked.len(), 1, "sent as plain text at once: {asked:?}");
        assert!(out.ends_with("TEXT<br><a href=\"https://a.example/\">evil</a></p>"));
    }

    #[test]
    fn a_link_around_blocks_stays_around_them() {
        let html = "<a href=\"https://a.example/\">top<div>one</div>two</a> three <a href=\"https://b.example/\"><img src=\"data:,\"></a>";
        assert_eq!(
            same(html),
            "<a href=\"https://a.example/\">TOP<div>ONE</div>TWO</a> THREE <a href=\"https://b.example/\"><img src=\"data:,\"></a>"
        );
    }

    #[test]
    fn wrapped_lines_of_plain_text_are_one_block() {
        let long = "this line is so long that the mail program had to wrap it";
        let html = format!("<pre class=\"plain\">hi\n\n{long}\nhere.\n- a\n- b\n&gt; old\n</pre>");
        let (out, asked) = run(&html, |t| t);
        let mut texts = asked.concat();
        texts.sort();
        assert_eq!(texts, ["a", "b", "hi", "old", &format!("{long} here.")]);
        assert_eq!(
            out,
            format!(
                "<pre class=\"plain\">HI\n\n{} HERE.\n- A\n- B\n&gt; OLD\n</pre>",
                long.to_uppercase()
            )
        );
    }

    #[test]
    fn known_texts_are_not_asked_for_again() {
        let mut known = Texts::from([("one".to_owned(), "bir".to_owned())]);
        let mut asked = Vec::new();
        let mut translate = |texts: &[String]| {
            asked.extend(texts.to_vec());
            Ok(Outcome::Done(vec![String::new(); texts.len()]))
        };
        let out = translated(
            "<p>one</p><p>two</p>",
            &Hiding::default(),
            &mut known,
            &mut translate,
        )
        .unwrap();
        // No answer for a text shows the original.
        assert_eq!(out, Outcome::Done("<p>bir</p><p>two</p>".to_owned()));
        assert_eq!(asked, ["two"]);
        assert_eq!(known.len(), 2);
    }

    #[test]
    fn hidden_and_visible_text_are_never_mixed() {
        let css = "@media print { p, td .Pre:hover { DISPLAY: /**/ none !important } }\n#gone { font-size: 0px } .big { font-size: 0.9em; opacity: 1 }";
        for hidden in [
            "style=\"color:red; Display : none\"",
            "style=\"font-size:1px\"",
            "style=\"opacity:0.0;x:1\"",
            "class=\"a pre\"",
            "id=\"gone\"",
            "title=\" style=\" style=\"display:none\"",
        ] {
            let html = format!(
                "<div><span {hidden}>a long text that <b>nobody</b> sees</span>due now</div>"
            );
            let (out, asked) = styled(css, &html, |t| t);
            assert_eq!(
                asked,
                [["a long text that nobody sees", "due now"]],
                "{hidden}"
            );
            assert!(out.ends_with("</span>DUE NOW</div>"), "{out}");
            let link = format!(
                "<p>see <a href=\"https://a.example/\"><i {hidden}>not</i>this</a> <a {hidden}>x</a> now</p>"
            );
            let out = styled(css, &link, |t| t).0;
            assert!(
                out.contains("</i>THIS</a>") && out.ends_with(">X</a> NOW</p>"),
                "{out}"
            );
        }
        let html =
            "<p>one <b class=\"big\" style=\"max-width:100px;font-size:1em\">two</b> three</p>";
        assert_eq!(styled(css, html, |t| t).1, [["one two three"]]);
        assert_eq!(
            styled("[x] { display: none }", html, |t| t)
                .1
                .concat()
                .len(),
            3
        );
    }

    #[test]
    fn a_short_answer_is_an_error() {
        let result = translated(
            "<p>one</p>",
            &Hiding::default(),
            &mut Texts::new(),
            &mut |_| Ok(Outcome::Done(vec![])),
        );
        assert!(matches!(result, Err(CoreError::Translate)));
    }
}
