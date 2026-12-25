//! Finds text that a mail's HTML has but hides with CSS, so a program that
//! reads the plain text can be told what the user did not see.
//!
//! A help, not a proof: it knows the usual ways (`display: none` and the
//! like) in `style` attributes and in simple rules of a style sheet. Rules
//! for some screens only (`@media`), nested selectors, tiny letters, and
//! letters in the colour of the background are not judged.

use super::translate::{Token, attribute, subject, tag_name, tokens, unescape, without_comments};
use std::collections::BTreeSet;

/// Elements without an end tag.
const VOID: [&str; 6] = ["area", "br", "col", "hr", "img", "wbr"];

/// `html`, a sanitised document, without the elements that its own styles or
/// the style sheet `styles` hide.
pub(super) fn shown_html(html: &str, styles: &str) -> String {
    let rules = hiding_rules(styles);
    let mut out = String::with_capacity(html.len());
    // The open elements, and whether each is hidden or inside a hidden one.
    let mut open: Vec<(&str, bool)> = Vec::new();
    for token in tokens(html) {
        let hidden = open.last().is_some_and(|(_, h)| *h);
        let Token::Tag(tag) = token else {
            if !hidden {
                out.push_str(token.raw());
            }
            continue;
        };
        match tag_name(tag) {
            (name, _) if VOID.contains(&name) => {}
            (name, false) => open.push((name, hidden || is_hidden(tag, &rules))),
            (name, true) => {
                if let Some(at) = open.iter().rposition(|(n, _)| *n == name) {
                    open.truncate(at);
                }
            }
        }
        // Tags stay: they keep the words around a hidden element apart.
        out.push_str(tag);
    }
    out
}

/// The `.class`, `#id` and `tag` selectors whose rules hide an element.
fn hiding_rules(styles: &str) -> BTreeSet<String> {
    let css = without_comments(&styles.to_ascii_lowercase());
    let mut out = BTreeSet::new();
    let mut rest = css.as_str();
    while let Some((selectors, after)) = rest.split_once('{') {
        // `@import "x";` can stand in front of a rule.
        let selectors = selectors.rsplit(';').next().unwrap_or("").trim();
        if selectors.starts_with('@') {
            rest = after_block(after);
            continue;
        }
        let (rule, next) = after.split_once('}').unwrap_or((after, ""));
        rest = next;
        if !removes(rule) {
            continue;
        }
        let simple = |s: &&str| !s.contains(|c: char| c.is_whitespace() || ">+~[:*".contains(c));
        let each = selectors.split(',').map(str::trim);
        out.extend(each.filter(|s| !s.is_empty()).filter(simple).map(subject));
    }
    out
}

/// What follows the `}` of a block whose `{` was just read.
fn after_block(css: &str) -> &str {
    let mut depth = 1;
    for (i, b) in css.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &css[i + 1..];
        }
    }
    ""
}

fn is_hidden(tag: &str, rules: &BTreeSet<String>) -> bool {
    if let Some(style) = attribute(tag, "style") {
        let style = without_comments(&unescape(style).to_ascii_lowercase());
        if removes(&style) {
            return true;
        }
        // Its own style wins over the style sheet.
        if style.contains("display") || style.contains("visibility") {
            return false;
        }
    }
    let has = |mark: &str, name: &str| rules.contains(&format!("{mark}{name}").to_lowercase());
    !rules.is_empty()
        && (has("", tag_name(tag).0)
            || attribute(tag, "id").is_some_and(|id| has("#", id.trim()))
            || attribute(tag, "class").is_some_and(|c| c.split_whitespace().any(|c| has(".", c))))
}

/// Whether declarations in lower case remove an element from view.
fn removes(css: &str) -> bool {
    let mut clipped = false;
    let mut flat = false;
    for declaration in css.split(';') {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_end_matches("!important").trim_end();
        let zero = || {
            let number = value.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            number.parse::<f32>() == Ok(0.0)
        };
        match name.trim() {
            "display" if value == "none" => return true,
            "visibility" if matches!(value, "hidden" | "collapse") => return true,
            "opacity" if zero() => return true,
            "overflow" => clipped = value == "hidden",
            "max-height" | "height" if zero() => flat = true,
            _ => {}
        }
    }
    clipped && flat
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str, styles: &str) -> String {
        let shown = shown_html(html, styles);
        let words = tokens(&shown).into_iter().filter_map(|t| match t {
            Token::Tag(_) => None,
            t => Some(t.raw()),
        });
        words.collect::<Vec<_>>().join("")
    }

    #[test]
    fn leaves_out_what_a_style_attribute_hides() {
        for style in [
            "display:none",
            "color: red; DISPLAY : none !important",
            "visibility: hidden",
            "opacity: 0",
            "max-height: 0px; overflow: hidden",
            "/* a */display:none",
        ] {
            let html = format!("a<div style=\"{style}\">b<br><p>c</p>d</div>e");
            assert_eq!(text(&html, ""), "ae", "{style}");
        }
        for style in [
            "display:block",
            "opacity:0.9",
            "max-height:0",
            "height:10px;overflow:hidden",
        ] {
            let html = format!("a<div style=\"{style}\">b</div>c");
            assert_eq!(text(&html, ""), "abc", "{style}");
        }
    }

    #[test]
    fn leaves_out_what_a_simple_rule_hides() {
        let css = "@import 'x'; .a, #b { display: none } i{visibility:hidden}";
        let html = "1<p class=\"x A\">2</p><p id=\"b\">3</p><i>4</i><p class=\"a\" style=\"display:block\">5</p>";
        assert_eq!(text(html, css), "15");
    }

    #[test]
    fn a_rule_for_some_screens_or_places_hides_nothing() {
        let html = "<p class=\"a\">1</p>";
        for css in [
            "@media (max-width: 600px) { .b { color: red } .a { display: none } }",
            ".b .a { display: none }",
            ".a:hover { display: none }",
            "* { display: none }",
            ".a { display: none",
        ] {
            let hidden = css == ".a { display: none";
            assert_eq!(text(html, css).is_empty(), hidden, "{css}");
        }
    }

    #[test]
    fn a_missing_end_tag_ends_with_its_parent() {
        assert_eq!(text("<div><b style=\"display:none\">1</div>2", ""), "2");
    }
}
