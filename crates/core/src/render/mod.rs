//! Turns a parsed mail into a self-contained, inert HTML document for the
//! sandboxed mail frame (main design §7, spikes S5 and S6).
//!
//! Layers: an `ammonia` allowlist removes scripts, forms, event handlers
//! and every tag that can navigate or embed; remote references are removed
//! (or, once allowed, pointed at the `mail://` proxy); the document CSP only
//! lets `mail:` and `data:` images and the one pinned [`FRAME_SCRIPT`] run.

mod shown;
mod translate;

pub use translate::{Texts, Translate};

use crate::Result;
use crate::mime::{self, ParsedMessage, PartInfo};
use crate::translate::Outcome;
use base64::Engine;
use mail_parser::decoders::html::html_to_text;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// The only script a mail document may run: it reports the document
/// height to the parent and turns link clicks into `{open, text}` messages,
/// so links never navigate the frame. It also sends the text the reader sees,
/// for a summary.
pub const FRAME_SCRIPT: &str = include_str!("frame.js");

/// What to do with images and styles that live on other servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePolicy {
    Block,
    /// Images point at `mail://localhost/remote/<mail>/<n>`; Rust fetches
    /// them. CSS backgrounds and `srcset` stay blocked.
    Allow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOpts {
    pub plain: bool,
    pub remote: RemotePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub html: String,
    /// Value of the document's `Content-Security-Policy` header.
    pub csp: String,
    /// Remote references removed; above zero the UI offers "Show images". Zero
    /// with `Allow`: what is still blocked then, no click can show.
    pub remote_count: u32,
    /// Originals of the proxied images, in `n` order (`Allow` only).
    pub remote_urls: Vec<String>,
}

/// The CSP for every mail document.
pub fn csp() -> String {
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(FRAME_SCRIPT));
    format!(
        "default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'; script-src 'sha256-{hash}'"
    )
}

/// `mail` names the mail in the addresses of its images.
pub fn render(parsed: &ParsedMessage, mail: impl Display, opts: &RenderOpts) -> Rendered {
    document(body(parsed, &mail, opts))
}

/// [`render`] with the text translated: the same document, so the same
/// links, images and [`csp`]. Texts in `known` are not translated again; new
/// ones are added to it, for a later render of the same mail. Folded history
/// is translated, and opened, only with `quotes`.
pub fn render_translated(
    parsed: &ParsedMessage,
    mail: impl Display,
    opts: &RenderOpts,
    quotes: bool,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Outcome<Rendered>> {
    let mut body = body(parsed, &mail, opts);
    match translate::translated_body(&body.html, &body.styles, quotes, known, translate)? {
        Outcome::Done(html) => body.html = html,
        Outcome::Stopped(why) => return Ok(Outcome::Stopped(why)),
    }
    Ok(Outcome::Done(document(body)))
}

/// A subject, translated by the rules of [`render_translated`].
pub fn translated_line(
    line: &str,
    known: &mut Texts,
    translate: &mut Translate,
) -> Result<Outcome<String>> {
    translate::translated_line(line, known, translate)
}

/// The text of a mail for finding its language: without addresses and, if
/// there is enough else, without quoted history.
pub(crate) fn reading_text(parsed: &ParsedMessage) -> String {
    let opts = RenderOpts {
        plain: false,
        remote: RemotePolicy::Block,
    };
    translate::reading_text(&body(parsed, &0, &opts).html)
}

/// The words of a mail's text that its HTML has only in elements it hides,
/// each once, in order: the user does not see them, a reader of the text
/// does. Finds the usual ways to hide, not all of them.
pub fn words_hidden_in_html(parsed: &ParsedMessage) -> Vec<String> {
    let (Some(text), Some(_)) = (&parsed.text, &parsed.html) else {
        return Vec::new();
    };
    let opts = RenderOpts {
        plain: false,
        remote: RemotePolicy::Block,
    };
    let body = body(parsed, &0, &opts);
    let shown = shown::shown_html(&body.html, &body.styles);
    if shown.len() == body.html.len() {
        return Vec::new();
    }
    let words = |html: &str| mime::words(&html_to_text(html)).collect::<HashSet<_>>();
    let mut shown = words(&shown);
    let all = words(&body.html);
    text.split_whitespace()
        .filter(|token| !token.contains("://"))
        .flat_map(mime::words)
        .filter(|w| all.contains(w) && shown.insert(w.clone()))
        .collect()
}

/// `text`, which a mail document sent, without addresses, quoted lines and
/// empty lines.
pub(crate) fn plain_lines(text: &str) -> String {
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('>'));
    let lines = lines.map(|l| {
        let words = l.split_whitespace().filter(|w| !translate::is_address(w));
        words.collect::<Vec<_>>().join(" ")
    });
    lines
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The sanitised content of a mail, before [`document`] wraps it.
struct Body {
    html: String,
    styles: String,
    /// Follows the theme of the app; see [`has_own_colours`].
    themed: bool,
    remote_count: u32,
    remote_urls: Vec<String>,
}

fn body(parsed: &ParsedMessage, mail: &dyn Display, opts: &RenderOpts) -> Body {
    match (&parsed.html, opts.plain) {
        (Some(html), false) => {
            let s = sanitize(html, &parsed.parts, mail, opts.remote);
            let (styles, css_removed) = style_blocks(html);
            Body {
                html: s.html,
                styles,
                themed: !has_own_colours(html),
                remote_count: match opts.remote {
                    RemotePolicy::Block => s.removed + css_removed,
                    RemotePolicy::Allow => 0,
                },
                remote_urls: s.proxied,
            }
        }
        _ => Body {
            html: plain_html(parsed.text.as_deref().unwrap_or("")),
            styles: String::new(),
            themed: true,
            remote_count: 0,
            remote_urls: Vec::new(),
        },
    }
}

fn document(body: Body) -> Rendered {
    // Last and `!important`: a mail that asks for dark itself would get the dark
    // page without the dark rules that `light_only` turned off.
    let scheme = if body.themed {
        "light dark"
    } else {
        "light !important"
    };
    let (styles, content) = (body.styles, body.html);
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>{BASE_CSS}</style><style>{styles}</style><style>:root{{color-scheme: {scheme};}}</style></head><body>{content}<script>{FRAME_SCRIPT}</script></body></html>"
    );
    Rendered {
        html,
        csp: csp(),
        remote_count: body.remote_count,
        remote_urls: body.remote_urls,
    }
}

const BASE_CSS: &str = "body{margin:0;padding:4px 2px;font:16px/1.5 -apple-system,BlinkMacSystemFont,\"SF Pro Text\",system-ui,sans-serif;overflow-wrap:anywhere}img{max-width:100%;height:auto}pre.plain{white-space:pre-wrap;font:inherit;margin:0}";

/// A mail that sets its own colours or backgrounds is shown as a white
/// card in both themes; one without follows the app's theme.
fn has_own_colours(html: &str) -> bool {
    let l = html.to_ascii_lowercase();
    ["bgcolor", "background", "color:", "<style"]
        .iter()
        .any(|k| l.contains(k))
}

struct Sanitized {
    html: String,
    removed: u32,
    proxied: Vec<String>,
}

pub(crate) const GENERIC_ATTRS: [&str; 16] = [
    "id",
    "style",
    "class",
    "align",
    "valign",
    "width",
    "height",
    "bgcolor",
    "border",
    "cellpadding",
    "cellspacing",
    "dir",
    "color",
    "face",
    "size",
    "background",
];

/// Reads the start of `url` as a browser does: it skips control characters
/// and spaces in front, and tabs and line breaks anywhere.
fn is_remote(url: &str) -> bool {
    let u: String = url
        .trim_start_matches(|c: char| c.is_control() || c.is_whitespace())
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .take("https:".len())
        .collect::<String>()
        .to_ascii_lowercase();
    u.starts_with("http:") || u.starts_with("https:") || u.starts_with("//")
}

fn is_data(url: &str) -> bool {
    // Only ASCII spaces: with another one in front the value is relative.
    url.trim_ascii_start()
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
}

/// Grey box shown in place of a blocked image; keeps its size attributes.
const BLOCKED_IMG: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16'%3E%3Crect width='16' height='16' fill='%23d8d8d8'/%3E%3C/svg%3E";

/// Each image of a mail makes the app read the whole mail again.
const MAX_OWN_IMAGES: usize = 200;

fn sanitize(html: &str, parts: &[PartInfo], mail: &dyn Display, policy: RemotePolicy) -> Sanitized {
    let html = &open_noscript(html);
    let own: HashMap<String, u32> = parts
        .iter()
        .rev()
        .filter_map(|p| {
            let id = p.content_id.as_deref()?.trim().trim_matches(['<', '>']);
            Some((id.to_owned(), p.idx))
        })
        .collect();
    let mail = mail.to_string();
    let own_shown = AtomicUsize::new(0);
    let removed = Arc::new(Mutex::new(0u32));
    let proxied = Arc::new(Mutex::new(Vec::<String>::new()));
    let (r, p) = (removed.clone(), proxied.clone());
    let mut builder = cleaner(html);
    builder.attribute_filter(move |el, attr, val| match attr {
        "style" => {
            let (css, n) = strip_remote_css(val);
            *r.lock().unwrap() += n;
            Some(Cow::Owned(css))
        }
        // The class of our folded history, see `fold_quotes`.
        "class" if el == "details" => None,
        "src" if val.trim_start().to_ascii_lowercase().starts_with("cid:") => {
            let cid = val.trim_start()[4..].trim();
            match own.get(cid) {
                Some(idx) if own_shown.fetch_add(1, Ordering::Relaxed) < MAX_OWN_IMAGES => {
                    Some(Cow::Owned(format!("mail://localhost/att/{mail}/{idx}")))
                }
                _ => Some(Cow::Borrowed(BLOCKED_IMG)),
            }
        }
        // Only inline data: a relative value would resolve against the mail's
        // own `mail://` address and could request it with `images=1`.
        "background" if !is_data(val) => {
            *r.lock().unwrap() += u32::from(is_remote(val));
            None
        }
        "src" | "srcset" | "poster" if is_remote(val) => {
            if el == "img" && attr == "src" {
                if policy == RemotePolicy::Allow {
                    let mut list = p.lock().unwrap();
                    list.push(val.trim().to_owned());
                    return Some(Cow::Owned(format!(
                        "mail://localhost/remote/{mail}/{}",
                        list.len() - 1
                    )));
                }
                *r.lock().unwrap() += 1;
                return Some(Cow::Borrowed(BLOCKED_IMG));
            }
            *r.lock().unwrap() += 1;
            None
        }
        _ => Some(Cow::Borrowed(val)),
    });
    let clean = builder
        .add_tags(["font", "center", "details", "summary"])
        .add_tag_attributes("blockquote", ["type"])
        .add_generic_attributes(GENERIC_ATTRS)
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .clean(html)
        .to_string();
    let clean = fold_quotes(&clean);
    let removed = *removed.lock().unwrap();
    let proxied = std::mem::take(&mut *proxied.lock().unwrap());
    Sanitized {
        html: clean,
        removed,
        proxied,
    }
}

/// The default sanitiser, which also drops the text of `<title>`: that names
/// the page and is no part of it. A title that is never closed holds the rest
/// of `html`, so its text stays.
pub(crate) fn cleaner(html: &str) -> ammonia::Builder<'static> {
    let lower = html.to_ascii_lowercase();
    let mut builder = ammonia::Builder::default();
    if lower.rfind("<title") < lower.rfind("</title") {
        builder.add_clean_content_tags(["title"]);
    }
    builder
}

/// Renames each `<noscript>`. Our parser takes its content for one text, as a
/// browser that runs scripts does, so the reader would see markup. The scripts
/// of a mail never run, so its content is ordinary content.
pub(crate) fn open_noscript(html: &str) -> Cow<'_, str> {
    const NAME: &str = "noscript";
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut pos = 0;
    for (at, _) in lower.match_indices(NAME) {
        if lower[..at].ends_with('<') || lower[..at].ends_with("</") {
            out.push_str(&html[pos..at]);
            out.push_str("nojs");
            pos = at + NAME.len();
        }
    }
    if pos == 0 {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[pos..]);
    Cow::Owned(out)
}

/// Answers `prefers-color-scheme` as a light window does: a mail with its own
/// colours is a light card in both themes. Its dark rules alone would leave
/// dark text on a dark page, as the sanitiser drops attributes they need.
fn light_only(css: &str) -> String {
    const NAME: &str = "prefers-color-scheme";
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut pos = 0;
    for (at, _) in lower.match_indices(NAME) {
        let Some(value) = lower[at + NAME.len()..].trim_start().strip_prefix(':') else {
            continue;
        };
        let value = value.trim_start();
        let (word, answer) = if value.starts_with("dark") {
            ("dark", "max-width:0")
        } else if value.starts_with("light") {
            ("light", "min-width:0")
        } else {
            continue;
        };
        out.push_str(&css[pos..at]);
        out.push_str(answer);
        pos = css.len() - value.len() + word.len();
    }
    out.push_str(&css[pos..]);
    out
}

/// Removes CSS escapes (`\\75`, `\\u`, `\\` + newline), so an escaped
/// `url(` or `@import` cannot hide from the scan. Removing never creates
/// markup such as `<`, and a `url(` formed by the removal is still seen.
fn drop_css_escapes(css: &str) -> Cow<'_, str> {
    if !css.contains('\\') {
        return Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let mut it = css.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = 0;
        while hex < 6 && it.peek().is_some_and(char::is_ascii_hexdigit) {
            it.next();
            hex += 1;
        }
        if hex > 0 {
            if it.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                it.next();
            }
        } else {
            it.next();
        }
    }
    Cow::Owned(out)
}

/// Whether what follows `url(` is a `data:` address.
fn is_data_value(css: &str) -> bool {
    let value = css.trim_ascii_start();
    is_data(value.strip_prefix(['"', '\'']).unwrap_or(value))
}

/// Removes `@import` rules and every `url(…)` value but `data:` from CSS, and
/// disables `image-set(…)`, which also loads plain strings. Returns the CSS
/// and how many remote references it removed.
///
/// It does not parse the CSS, so two things must hold: a removed piece leaves
/// something behind, or its neighbours could join to a new `url(`; and no
/// text is copied without a look, as it may be in a comment or a string.
pub(crate) fn strip_remote_css(css: &str) -> (String, u32) {
    let css = drop_css_escapes(css);
    let css = css.as_ref();
    // Same length as `css`, so a position counts for both.
    let lower = css.to_ascii_lowercase();
    let mut url = Finder::new(&lower, "url(");
    let mut import = Finder::new(&lower, "@import");
    let mut set = Finder::new(&lower, "image-set(");
    let mut out = String::with_capacity(css.len());
    let mut n = 0;
    let mut pos = 0;
    loop {
        let next = [url.from(pos), import.from(pos), set.from(pos)];
        let Some(at) = next.into_iter().flatten().min() else {
            out.push_str(&css[pos..]);
            break;
        };
        if next[2] == Some(at) {
            // An unknown function makes the browser drop the declaration.
            out.push_str(&css[pos..at]);
            out.push_str("blocked(");
            pos = at + "image-set(".len();
        } else if next[0] == Some(at) {
            let value = at + "url(".len();
            if is_data_value(&css[value..]) {
                out.push_str(&css[pos..value]);
                pos = value;
                continue;
            }
            let close = css[at..].find(')').map(|e| at + e);
            let inner = css[value..close.unwrap_or(css.len())]
                .trim()
                .trim_matches(|c| c == '"' || c == '\'');
            out.push_str(&css[pos..at]);
            // `mail:` and relative URLs too: CSS must never reach the
            // remote-image route or reload the mail with images on.
            out.push_str("none");
            n += u32::from(is_remote(inner) || inner.to_ascii_lowercase().starts_with("mail:"));
            pos = close.map_or(css.len(), |e| e + 1);
        } else {
            out.push_str(&css[pos..at]);
            // Keeps the two sides apart: joined, they could form a `url(`
            // that this scan has already passed.
            out.push(' ');
            n += 1;
            pos = css[at..].find(';').map_or(css.len(), |e| at + e + 1);
        }
    }
    (out, n)
}

/// Finds `word` in a text that is read from front to back, and looks at each
/// part of the text only once.
struct Finder<'a> {
    text: &'a str,
    word: &'static str,
    next: Option<usize>,
}

impl<'a> Finder<'a> {
    fn new(text: &'a str, word: &'static str) -> Self {
        let next = text.find(word);
        Finder { text, word, next }
    }

    /// The first `word` at or after `pos`, which never goes back.
    fn from(&mut self, pos: usize) -> Option<usize> {
        if self.next.is_some_and(|n| n < pos) {
            self.next = self.text[pos..].find(self.word).map(|i| pos + i);
        }
        self.next
    }
}

/// The text of every `<style>` element, cleaned, safe to put inside one
/// `<style>` element (no `</` can close it).
fn style_blocks(html: &str) -> (String, u32) {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut n = 0;
    let mut pos = 0;
    while let Some(s) = lower[pos..].find("<style") {
        let open_end = match lower[pos + s..].find('>') {
            Some(e) => pos + s + e + 1,
            None => break,
        };
        let close = lower[open_end..]
            .find("</style")
            .map_or(html.len(), |c| open_end + c);
        let (css, k) = strip_remote_css(&html[open_end..close]);
        out.push_str(&light_only(&css).replace("</", "<\\/"));
        out.push('\n');
        n += k;
        pos = close.max(open_end);
        if pos >= html.len() {
            break;
        }
        pos += 1;
    }
    (out, n)
}

/// The originals of the images `render` proxies under
/// [`RemotePolicy::Allow`], in `n` order.
pub fn remote_urls(parsed: &ParsedMessage) -> Vec<String> {
    match &parsed.html {
        Some(html) => sanitize(html, &parsed.parts, &0, RemotePolicy::Allow).proxied,
        None => Vec::new(),
    }
}

/// Whether a (sanitised) start tag opens quoted history: Gmail's
/// `gmail_quote`, Apple's `blockquote type=cite`, Outlook's reply header.
pub(crate) fn is_quote_start(tag: &str) -> bool {
    let t = tag.to_ascii_lowercase();
    (t.starts_with("<div") || t.starts_with("<blockquote"))
        && (t.contains("gmail_quote")
            || t.contains("type=\"cite\"")
            || t.contains("id=\"divrplyfwdmsg\"")
            || t.contains("id=\"appendonsend\""))
}

/// Whether the quoted block at the start of `html` is a forwarded mail, by the
/// line that Gmail, this app or Apple Mail puts first.
fn is_forward(html: &str) -> bool {
    let mut in_tag = false;
    let text = html.chars().filter(|&c| {
        let shown = !in_tag && c != '<';
        in_tag = c == '<' || in_tag && c != '>';
        shown
    });
    let start: String = text.skip_while(|c| c.is_whitespace()).take(24).collect();
    start.starts_with("---------- ") || start.starts_with("Begin forwarded message:")
}

/// Folds the first quoted block and everything after it in the same
/// parent into one `<details class="q">`. The open tag is inserted into
/// sanitised HTML and a second clean closes it where its parent ends.
/// A mail that starts its quotes with a forward stays open: that is what it
/// was sent for.
fn fold_quotes(clean: &str) -> String {
    let mut pos = 0;
    while let Some(i) = clean[pos..].find('<') {
        let start = pos + i;
        let end = clean[start..]
            .find('>')
            .map_or(clean.len(), |e| start + e + 1);
        if is_quote_start(&clean[start..end]) {
            if is_forward(&clean[start..]) {
                break;
            }
            let folded = format!(
                "{}<details class=\"q\"><summary>•••</summary>{}",
                &clean[..start],
                &clean[start..]
            );
            return ammonia::Builder::default()
                .add_tags(["font", "center", "details", "summary"])
                .add_tag_attributes("blockquote", ["type"])
                .add_generic_attributes(GENERIC_ATTRS)
                .url_schemes(HashSet::from(["http", "https", "mailto", "data", "mail"]))
                .url_relative(ammonia::UrlRelative::Deny)
                .link_rel(Some("noopener noreferrer"))
                .clean(&folded)
                .to_string();
        }
        pos = end;
    }
    clean.to_owned()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Plain text as HTML: escaped, with `http`, `https` and `mailto` links.
fn plain_html(text: &str) -> String {
    let mut out = String::from("<pre class=\"plain\">");
    let mut last = 0;
    for (start, word) in words_with_pos(text) {
        let lower = word.to_ascii_lowercase();
        if !["http://", "https://", "mailto:"]
            .iter()
            .any(|p| lower.starts_with(p))
        {
            continue;
        }
        let link = word.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"']);
        if link.len() <= 8 {
            continue;
        }
        out.push_str(&escape(&text[last..start]));
        let l = escape(link);
        out.push_str(&format!("<a href=\"{l}\">{l}</a>"));
        last = start + link.len();
    }
    out.push_str(&escape(&text[last..]));
    out.push_str("</pre>");
    out
}

fn words_with_pos(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_whitespace()
        .map(move |w| (w.as_ptr() as usize - text.as_ptr() as usize, w))
}
