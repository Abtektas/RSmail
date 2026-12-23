//! `theme.toml`: the user's colours and sizes for the window.
//!
//! No text of the file reaches the page. A colour is read into three bytes
//! and a size into a number, and the CSS value is written from those, so
//! there is nothing to inject. One mistake refuses the whole file: half a
//! theme may be unreadable.

use super::commands::syntax_error;
use super::files;
use serde::{Serialize, Serializer};
use std::fmt;
use std::path::Path;

pub const FILE: &str = "theme.toml";

/// The colour tokens of `theme.css`, without the dashes.
const COLOURS: &[&str] = &[
    "bg", "side", "list", "ink", "ink2", "mute", "line", "hover", "sel", "acc", "onacc", "accbg",
    "accink", "hit", "hitink", "card", "field", "warn", "warnbg",
];

/// Sizes in pixels: token, smallest, largest. `theme.css` has no such tokens
/// yet; the window still writes 380px and 760px out.
const SIZES: &[(&str, u16, u16)] = &[
    // Widest the mail list gets.
    ("list-width", 300, 560),
    // Widest a mail gets.
    ("reading-width", 480, 1200),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Colour([u8; 3]),
    Px(u16),
}

/// The CSS value.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Colour([r, g, b]) => write!(f, "#{r:02x}{g:02x}{b:02x}"),
            Value::Px(n) => write!(f, "{n}px"),
        }
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// One token to set, in the order of the tables above.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// Without the leading dashes.
    pub name: &'static str,
    pub value: Value,
}

/// Only the tokens the user has set. Empty without a file.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    pub light: Vec<Token>,
    pub dark: Vec<Token>,
    /// For light and dark.
    pub sizes: Vec<Token>,
}

/// The theme, or a sentence for the user on each mistake.
pub fn load(dir: &Path) -> Result<Theme, Vec<String>> {
    match files::read(dir, FILE) {
        Ok(Some(text)) => parse(&text),
        Ok(None) => Ok(Theme::default()),
        Err(problem) => Err(vec![problem]),
    }
}

/// Checks one line of a section.
type Reader = fn(&str, &toml::Value) -> Result<Token, String>;

fn parse(text: &str) -> Result<Theme, Vec<String>> {
    let file = text
        .parse::<toml::Table>()
        .map_err(|e| vec![syntax_error(FILE, text, &e)])?;
    let mut theme = Theme::default();
    let mut problems = Vec::new();
    for (section, content) in file {
        let (tokens, read): (_, Reader) = match section.as_str() {
            "light" => (&mut theme.light, colour),
            "dark" => (&mut theme.dark, colour),
            "sizes" => (&mut theme.sizes, size),
            _ => {
                problems.push(format!(
                    "unknown entry {section:?}; known are [light], [dark] and [sizes]"
                ));
                continue;
            }
        };
        let toml::Value::Table(content) = content else {
            problems.push(format!("{section} must be a section: [{section}]"));
            continue;
        };
        for (name, value) in content {
            match read(&name, &value) {
                Ok(token) => tokens.push(token),
                Err(e) => problems.push(format!("[{section}] {name:?}: {e}")),
            }
        }
    }
    if problems.is_empty() {
        Ok(theme)
    } else {
        Err(problems)
    }
}

fn colour(name: &str, value: &toml::Value) -> Result<Token, String> {
    let name = COLOURS
        .iter()
        .find(|c| **c == name)
        .ok_or("no such colour")?;
    let value = value
        .as_str()
        .and_then(rgb)
        .ok_or("a colour is written as \"#rrggbb\"")?;
    Ok(Token {
        name,
        value: Value::Colour(value),
    })
}

fn rgb(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#')?;
    // `from_str_radix` alone would take a "+" too.
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn size(name: &str, value: &toml::Value) -> Result<Token, String> {
    let &(name, min, max) = SIZES
        .iter()
        .find(|(s, ..)| *s == name)
        .ok_or("no such size")?;
    let value = value
        .as_integer()
        .and_then(|n| u16::try_from(n).ok())
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("must be a whole number of pixels from {min} to {max}"))?;
    Ok(Token {
        name,
        value: Value::Px(value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn css(tokens: &[Token]) -> Vec<String> {
        tokens
            .iter()
            .map(|t| format!("--{}: {}", t.name, t.value))
            .collect()
    }

    #[test]
    fn colours_and_sizes_are_read() {
        let theme = parse(
            r##"
            [light]
            acc = "#0B5FCC"
            [dark]
            bg = "#000000"
            acc = "#5aa2ff"
            [sizes]
            list-width = 420
            "##,
        )
        .unwrap();
        assert_eq!(css(&theme.light), ["--acc: #0b5fcc"]);
        assert_eq!(css(&theme.dark), ["--acc: #5aa2ff", "--bg: #000000"]);
        assert_eq!(css(&theme.sizes), ["--list-width: 420px"]);
        assert_eq!(
            serde_json::to_value(&theme).unwrap()["light"],
            serde_json::json!([{"name": "acc", "value": "#0b5fcc"}])
        );
        assert_eq!(parse(""), Ok(Theme::default()));
    }

    #[test]
    fn css_is_refused_in_values() {
        for bad in [
            "red",
            "#fff",
            "#0b5fcc80",
            "0b5fcc",
            "#0b5fcg",
            "#+b5fcc",
            " #0b5fcc",
            "#0b5fcc ",
            "#0b5fcc;",
            "#0b5fcc; } body { display: none",
            "#0b5fcc\\n",
            "#0b5fcc/**/",
            "url(https://example.com/x)",
            "rgb(0, 0, 0)",
            "var(--ink)",
            "expression(alert(1))",
            "</style><script>",
            "#éé5f",
            "",
        ] {
            let e = parse(&format!("[light]\nacc = \"{bad}\"")).unwrap_err();
            assert_eq!(
                e,
                ["[light] \"acc\": a colour is written as \"#rrggbb\""],
                "{bad:?}"
            );
        }
        for bad in ["1", "true", "[\"#0b5fcc\"]", "{ x = \"#0b5fcc\" }"] {
            assert!(parse(&format!("[dark]\nacc = {bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn css_is_refused_in_names() {
        for bad in [
            "--acc",
            "ACC",
            "background",
            "acc: red; --bg",
            "color-scheme",
            "list-width",
            "",
        ] {
            let e = parse(&format!("[light]\n{bad:?} = \"#0b5fcc\"")).unwrap_err();
            assert!(e[0].ends_with("no such colour"), "{e:?}");
        }
        for bad in ["css = \"x\"", "import = \"x\"", "[fonts]\nx = 1"] {
            let e = parse(bad).unwrap_err();
            assert!(e[0].starts_with("unknown entry"), "{e:?}");
        }
        assert!(parse("light = \"#0b5fcc\"").is_err());
    }

    #[test]
    fn sizes_have_limits() {
        for (name, min, max) in SIZES {
            for good in [min, max] {
                assert!(parse(&format!("[sizes]\n{name} = {good}")).is_ok());
            }
            for bad in [
                (min - 1).to_string(),
                (max + 1).to_string(),
                "-1".into(),
                "9223372036854775807".into(),
                format!("{min}.5"),
                "nan".into(),
                format!("\"{min}px\""),
                "\"calc(1px)\"".into(),
            ] {
                let e = parse(&format!("[sizes]\n{name} = {bad}")).unwrap_err();
                assert!(e[0].contains("whole number of pixels"), "{e:?}");
            }
        }
        assert!(parse("[sizes]\nacc = 400").is_err());
    }

    #[test]
    fn one_mistake_refuses_the_theme_and_all_are_told() {
        let e = parse("x = 1\n[light]\nacc = \"red\"\nink = \"#000000\"\n[sizes]\nlist-width = 1");
        assert_eq!(e.unwrap_err().len(), 3);
        let e = parse("[light]\nacc = #0b5fcc").unwrap_err();
        assert!(e[0].starts_with("theme.toml, line 2:"), "{e:?}");
    }

    #[test]
    fn a_linked_theme_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), Ok(Theme::default()));
        let other = dir.path().join("other.toml");
        std::fs::write(&other, "").unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join(FILE)).unwrap();
        assert!(load(dir.path()).unwrap_err()[0].contains("symbolic link"));
    }

    /// A colour added to or taken from `theme.css` belongs here too.
    #[test]
    fn the_colours_are_those_of_the_window() {
        let css = include_str!("../../../src/lib/theme.css");
        let light = css.split('}').next().unwrap();
        let tokens: Vec<_> = light
            .lines()
            .filter_map(|l| l.trim().strip_prefix("--")?.split_once(": #"))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(tokens, COLOURS);
    }
}
