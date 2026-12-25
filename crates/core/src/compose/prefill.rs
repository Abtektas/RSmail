//! Drafts started from an existing message: reply, reply all, forward.

use super::{Draft, DraftKind};
use crate::render::{cleaner, open_noscript, strip_remote_css};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Starts the quoted part of a reply or forward, so a reopened draft can
/// keep the quote out of the editor. An HTML comment: invisible in mail.
/// Gmail web drops it, so the quote itself is one `gmail_quote` element,
/// where `import` can find it again. Stored drafts hold it, so it keeps the
/// first name of the app.
pub const QUOTE_MARK: &str = "<!--rsmail-quote-->";

/// What prefill needs from the original message. The service fills it from
/// the store and the raw message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Original {
    pub gm_msgid: u64,
    /// Display string for the quote; never a reply target.
    pub from: String,
    /// `Name <addr>`, only when `From:` clearly names one address.
    pub sender: Option<String>,
    pub reply_to: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// Unix seconds.
    pub date: i64,
    pub message_id: Option<String>,
    pub references: Option<String>,
    /// HTML body from [`clean_quoted`] or [`clean_with_cids`].
    pub html: Option<String>,
    pub text: Option<String>,
}

/// `subject` with `prefix` in front, unless it already starts with a reply
/// or forward prefix of the same kind (`Re:`, or `Fwd:`/`Fw:`), in any case.
pub fn prefixed(subject: &str, prefix: &str) -> String {
    let lower = subject.trim_start().to_lowercase();
    let known: &[&str] = if prefix.eq_ignore_ascii_case("re:") {
        &["re:"]
    } else {
        &["fwd:", "fw:"]
    };
    if known.iter().any(|p| lower.starts_with(p)) {
        subject.to_owned()
    } else {
        format!("{prefix} {subject}")
    }
}

/// The bare address of `Name <a@x>` or `a@x`, lowercased.
pub fn addr_key(s: &str) -> String {
    let s = s.trim();
    let inner = match (s.rfind('<'), s.rfind('>')) {
        (Some(a), Some(b)) if a < b => &s[a + 1..b],
        _ => s,
    };
    inner.trim().to_lowercase()
}

/// Equal for two spellings of one mailbox: Gmail ignores dots before the
/// `@`, and `googlemail.com` is `gmail.com`. Only for comparing: mail goes to
/// the address as written.
pub fn mailbox_key(s: &str) -> String {
    let key = addr_key(s);
    match key.rsplit_once('@') {
        Some((name, "gmail.com" | "googlemail.com")) => {
            format!("{}@gmail.com", name.replace('.', ""))
        }
        _ => key,
    }
}

/// A reply or reply-all draft to `orig`. `me` is the account address;
/// `tz_offset_secs` is the local UTC offset used in the quote line.
pub fn reply(orig: &Original, me: &str, all: bool, tz_offset_secs: i32) -> Draft {
    let me = mailbox_key(me);
    // Empty when the mail names no clear address: the user fills in To.
    let target = orig
        .reply_to
        .clone()
        .or_else(|| orig.sender.clone())
        .unwrap_or_default();
    // Replying to one's own message goes to the people it was sent to, as
    // in Gmail.
    let own = mailbox_key(&target) == me;
    let mut seen = vec![me];
    let mut take = |list: &mut Vec<String>, a: &String| {
        let k = mailbox_key(a);
        if !k.is_empty() && !seen.contains(&k) {
            seen.push(k);
            list.push(a.clone());
        }
    };
    let mut to = Vec::new();
    let mut cc = Vec::new();
    if own {
        orig.to.iter().for_each(|a| take(&mut to, a));
    } else {
        take(&mut to, &target);
    }
    if all {
        orig.to.iter().for_each(|a| take(&mut to, a));
        orig.cc.iter().for_each(|a| take(&mut cc, a));
    }
    // A note to self: nobody else to answer, so back to me, as in Gmail.
    if own && to.is_empty() && cc.is_empty() {
        to.push(target.clone());
    }
    let references = match (&orig.references, &orig.message_id) {
        (Some(r), Some(m)) => Some(format!("{r} {m}")),
        (None, Some(m)) => Some(m.clone()),
        (r, None) => r.clone(),
    };
    Draft {
        id: None,
        kind: if all {
            DraftKind::ReplyAll
        } else {
            DraftKind::Reply
        },
        to,
        cc,
        bcc: Vec::new(),
        subject: prefixed(&orig.subject, "Re:"),
        html: format!(
            "<p></p>{QUOTE_MARK}<div class=\"gmail_quote\"><p>{}</p><blockquote \
             class=\"gmail_quote\" style=\"margin:0 0 0 .8ex;border-left:1px solid #ccc;\
             padding-left:1ex\">{}</blockquote></div>",
            escape(&on_line(orig, tz_offset_secs)),
            body_html(orig)
        ),
        text: String::new(),
        in_reply_to: orig.message_id.clone(),
        references,
        forward_of: None,
        attachments: Vec::new(),
        updated_at: 0,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    }
}

/// A forward draft of `orig`, without recipients. Attachments are added by
/// the service, which has the blobs.
pub fn forward(orig: &Original, tz_offset_secs: i32) -> Draft {
    let header = [
        "---------- Forwarded message ---------".to_owned(),
        format!("From: {}", escape(&orig.from)),
        format!("Date: {}", when(orig.date, tz_offset_secs)),
        format!("Subject: {}", escape(&orig.subject)),
        format!("To: {}", escape(&orig.to.join(", "))),
    ];
    let mut header = header.join("<br>");
    if !orig.cc.is_empty() {
        header.push_str(&format!("<br>Cc: {}", escape(&orig.cc.join(", "))));
    }
    Draft {
        id: None,
        kind: DraftKind::Forward,
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: prefixed(&orig.subject, "Fwd:"),
        html: format!(
            "<p></p>{QUOTE_MARK}<div class=\"gmail_quote\"><p>{header}</p>{}</div>",
            body_html(orig)
        ),
        text: String::new(),
        in_reply_to: None,
        references: None,
        forward_of: Some(orig.gm_msgid),
        attachments: Vec::new(),
        updated_at: 0,
        from: None,
        rev: 0,
        removed: false,
        sign: false,
        encrypt: false,
    }
}

/// `On Mon, 14 Dec 2026 at 12:15, Name <a@x> wrote:`
pub fn on_line(orig: &Original, tz_offset_secs: i32) -> String {
    format!(
        "On {}, {} wrote:",
        when(orig.date, tz_offset_secs),
        orig.from
    )
}

/// Attributes a quoted mail keeps for its look. Without `id` and `class`: its
/// `<style>` elements are gone, as they would also restyle the user's text.
const QUOTED_ATTRS: [&str; 14] = [
    "style",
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

/// CSS a quoted mail keeps. Nothing that takes an element out of its place
/// (`position`, `transform`): it could cover what the user wrote above.
/// What hides text stays, so hidden text does not show up in the quote.
const QUOTED_CSS: &[&str] = &[
    "background",
    "background-color",
    "background-image",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-width",
    "box-sizing",
    "clear",
    "color",
    "direction",
    "display",
    "float",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "height",
    "letter-spacing",
    "line-height",
    "list-style",
    "list-style-type",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "mso-hide",
    "opacity",
    "overflow",
    "overflow-wrap",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-transform",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "word-break",
    "word-wrap",
];

/// `html` sanitized for a quote: it keeps its colours and layout, but no CSS
/// that loads something and no `cid:` images.
pub fn clean_quoted(html: &str) -> String {
    let html = &open_noscript(html);
    readable(html, |mut builder, lost| {
        builder
            .attribute_filter(move |_, attr, val| quoted_attr(attr, val, &lost))
            .clean(html)
            .to_string()
    })
}

/// [`clean_quoted`] for a forward, keeping `cid:` images, and the
/// Content-IDs it shows. The caller must attach the parts they name.
pub fn clean_with_cids(html: &str) -> (String, Vec<String>) {
    let html = &open_noscript(html);
    readable(html, |builder, lost| {
        clean_with(builder, html, move |attr, val| {
            quoted_attr(attr, val, &lost)
        })
    })
}

/// Runs `clean` with the builder for a quote. If it sets the flag, as a
/// background picture without a colour behind it is gone, runs it again
/// without colours: white text would be left on white.
fn readable<T>(html: &str, clean: impl Fn(ammonia::Builder<'static>, Arc<AtomicBool>) -> T) -> T {
    let lost = Arc::new(AtomicBool::new(false));
    let cleaned = clean(quoted_builder(html, true), lost.clone());
    if lost.load(Ordering::Relaxed) {
        clean(quoted_builder(html, false), lost)
    } else {
        cleaned
    }
}

fn quoted_builder(html: &str, colours: bool) -> ammonia::Builder<'static> {
    let kept = |name: &&str| colours || !(*name == "color" || is_background(name));
    let mut b = cleaner(html);
    b.add_tags(["font", "center"])
        .add_generic_attributes(QUOTED_ATTRS.into_iter().filter(kept))
        .filter_style_properties(QUOTED_CSS.iter().copied().filter(kept).collect());
    b
}

fn is_background(name: &str) -> bool {
    name == "bgcolor" || name.starts_with("background")
}

/// The value of an attribute in a quote. Sets `lost` if a background picture
/// is removed and no colour takes its place.
fn quoted_attr<'v>(attr: &str, val: &'v str, lost: &AtomicBool) -> Option<Cow<'v, str>> {
    if attr == "background" {
        lost.store(true, Ordering::Relaxed);
        return None;
    }
    if attr != "style" {
        return Some(Cow::Borrowed(val));
    }
    let (css, removed) = strip_remote_css(val);
    // A comment could hide a declaration from the split below.
    if css.contains("/*") {
        return Some(Cow::Borrowed(""));
    }
    let lower = css.to_ascii_lowercase();
    let coloured = lower.split(';').any(|d| {
        is_background(d.trim_start()) && ["#", "rgb", "-color"].iter().any(|c| d.contains(c))
    });
    if removed > 0 && !coloured {
        lost.store(true, Ordering::Relaxed);
    }
    // A negative margin moves an element over what is above it.
    let moves = |d: &str| {
        d.to_ascii_lowercase().contains("margin")
            && d.rsplit(':').next().is_some_and(|v| v.contains('-'))
    };
    let kept: Vec<&str> = css.split(';').filter(|d| !moves(d)).collect();
    Some(Cow::Owned(kept.join(";")))
}

/// Runs `builder` on `html`, also allowing `cid:` images; returns the
/// Content-IDs they show. `value` may change an attribute.
pub(super) fn clean_with(
    mut builder: ammonia::Builder<'_>,
    html: &str,
    value: impl for<'v> Fn(&str, &'v str) -> Option<Cow<'v, str>> + Send + Sync + 'static,
) -> (String, Vec<String>) {
    let cids = Arc::new(Mutex::new(Vec::new()));
    let found = cids.clone();
    builder
        .add_url_schemes(["cid"])
        .attribute_filter(move |el, attr, val| {
            if el == "img"
                && attr == "src"
                && let Some((scheme, cid)) = val.trim().split_once(':')
                && scheme.eq_ignore_ascii_case("cid")
            {
                found.lock().unwrap().push(percent_decode(cid.trim()));
            }
            value(attr, val)
        });
    let clean = builder.clean(html).to_string();
    let cids = std::mem::take(&mut *cids.lock().unwrap());
    (clean, cids)
}

/// A `cid:` URL escapes what a Content-ID may hold (RFC 2392). Text that is
/// not a valid escape stays as it is.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |j: usize| b.get(j).and_then(|c| char::from(*c).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn body_html(orig: &Original) -> String {
    match (&orig.html, &orig.text) {
        (Some(h), _) => h.clone(),
        (None, Some(t)) => escape(t).replace('\n', "<br>"),
        (None, None) => String::new(),
    }
}

pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `Mon, 14 Dec 2026 at 12:15` for `unix + offset`.
fn when(unix: i64, tz_offset_secs: i32) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = unix + i64::from(tz_offset_secs);
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{}, {} {} {} at {:02}:{:02}",
        DAYS[days.rem_euclid(7) as usize],
        d,
        MONTHS[(m - 1) as usize],
        y,
        secs / 3600,
        secs % 3600 / 60
    )
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian
/// (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
