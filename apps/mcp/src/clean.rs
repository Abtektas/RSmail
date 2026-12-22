//! Makes mail text safe to hand to a model: no control or invisible
//! characters, and bounded in length.

/// Characters that show nothing, or reorder what is shown, and so can hide
/// text from the person while the model still reads it.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}'
        | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0e}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

fn visible(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().filter_map(|c| match c {
        '\n' | '\u{2028}' | '\u{2029}' => Some('\n'),
        '\t' => Some('\t'),
        c if c.is_control() || invisible(c) => None,
        c => Some(c),
    })
}

/// A one-line field (subject, name, file name) of at most `max` characters.
pub fn line(s: &str, max: usize) -> String {
    let mut chars = visible(s).map(|c| if c == '\n' || c == '\t' { ' ' } else { c });
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// `max` characters of a body from `offset`, and whether more follows.
pub fn body(s: &str, offset: usize, max: usize) -> (String, bool) {
    let mut chars = visible(s).skip(offset);
    let out = chars.by_ref().take(max).collect();
    (out, chars.next().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_hidden_characters() {
        let s = "a\u{200b}b\u{202e}c\u{e0041}d\x1b[2Je\u{feff}\u{9b}f\r\ng";
        assert_eq!(body(s, 0, 100).0, "abcd[2Jef\ng");
        assert_eq!(line("Ayşe\r\nFrom: x\ty", 100), "Ayşe From: x y");
    }

    #[test]
    fn bounds_by_characters() {
        assert_eq!(line("şşşş", 2), "şş…");
        assert_eq!(line("şş", 2), "şş");
        assert_eq!(body("abcdef", 2, 3), ("cde".into(), true));
        assert_eq!(body("abcdef", 4, 3), ("ef".into(), false));
        assert_eq!(body("abc", 9, 3), (String::new(), false));
    }
}
