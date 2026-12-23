//! `commands.toml`: the user's own programs and Apple Shortcuts.

use super::files;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

pub const FILE: &str = "commands.toml";

/// Longest title in characters: it is a menu line.
const MAX_TITLE: usize = 60;
const MAX_ID: usize = 40;

/// One entry, as it was checked. All of it is part of the consent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
    /// In one spelling: `cmd`, `ctrl`, `shift`, then a letter or digit.
    pub key: Option<String>,
    /// Absolute path.
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub input: Input,
}

/// What the program gets on standard input.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Input {
    /// One JSON object with the whole mail.
    #[default]
    Json,
    /// Only the text of the mail.
    Text,
}

/// The usable commands, and a sentence for the user on each entry that is
/// not. The sentences quote the file: they are not for the log.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub commands: Vec<Command>,
    pub problems: Vec<String>,
}

/// Reads the file anew each time, so an edit needs no restart.
pub fn load(dir: &Path) -> List {
    match files::read(dir, FILE) {
        Ok(Some(text)) => parse(&text),
        Ok(None) => List::default(),
        Err(problem) => List {
            commands: Vec::new(),
            problems: vec![problem],
        },
    }
}

fn parse(text: &str) -> List {
    let mut list = List::default();
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(e) => {
            list.problems.push(syntax_error(FILE, text, &e));
            return list;
        }
    };
    for (name, value) in table {
        match (name.as_str(), value) {
            ("command", toml::Value::Array(entries)) => {
                for (i, entry) in entries.into_iter().enumerate() {
                    let id = entry.get("id").and_then(|v| v.as_str()).map(str::to_owned);
                    match check(entry, &list.commands) {
                        Ok(command) => list.commands.push(command),
                        Err(e) => {
                            let id = id.map_or(String::new(), |id| format!(" ({id:?})"));
                            list.problems.push(format!("command {}{id}: {e}", i + 1));
                        }
                    }
                }
            }
            ("command", _) => list
                .problems
                .push("each command starts with [[command]], in double brackets".into()),
            (other, _) => list.problems.push(format!(
                "unknown entry {other:?}; only [[command]] is known"
            )),
        }
    }
    list
}

/// Where the text stops being TOML. Shared with `theme.toml`.
pub(super) fn syntax_error(file: &str, text: &str, e: &toml::de::Error) -> String {
    let line = e
        .span()
        .and_then(|s| text.get(..s.start))
        .map_or(1, |before| before.matches('\n').count() + 1);
    format!("{file}, line {line}: {}", e.message())
}

/// `good` are the entries above this one; the first with an id or key keeps it.
fn check(entry: toml::Value, good: &[Command]) -> Result<Command, String> {
    let mut c = Command::deserialize(entry).map_err(|e| e.message().to_owned())?;

    let id_char = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if c.id.is_empty() || c.id.len() > MAX_ID || !c.id.chars().all(id_char) {
        return Err(format!("id must be 1 to {MAX_ID} of a-z, 0-9 and \"-\""));
    }
    if good.iter().any(|g| g.id == c.id) {
        return Err("another command above has the same id".into());
    }
    if c.title.trim().is_empty() || c.title.chars().count() > MAX_TITLE {
        return Err(format!("title must have 1 to {MAX_TITLE} characters"));
    }
    if [&c.title, &c.program]
        .into_iter()
        .chain(&c.args)
        .any(|s| s.contains(hidden))
    {
        return Err("title, program and args must not hold line breaks, control characters or invisible characters".into());
    }
    let path = Path::new(&c.program);
    if !path.is_absolute() || path.components().any(|p| p == Component::ParentDir) {
        return Err(format!(
            "program must be a full path that starts with \"/\" and has no \"..\", not {:?}",
            c.program
        ));
    }
    if let Some(key) = &c.key {
        let key = parse_key(key)?;
        if let Some(other) = good.iter().find(|g| g.key.as_ref() == Some(&key)) {
            return Err(format!("key {key} already starts {:?}", other.id));
        }
        c.key = Some(key);
    }
    Ok(c)
}

/// Characters that make the consent dialog show something else than what
/// runs. The two joiners stay: emoji and some scripts need them.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}')
}

/// Keys that already do something. ⌘, and ⌘Enter need no line: a command
/// key ends in a letter or digit.
const TAKEN: &[(&str, &[&str])] = &[
    // `SearchField.svelte` does not look at ctrl.
    ("the search field", &["cmd+k", "cmd+ctrl+k"]),
    ("the command list", &["cmd+shift+p"]),
    (
        "the menu bar",
        &[
            "cmd+a",
            "cmd+c",
            "cmd+h",
            "cmd+m",
            "cmd+q",
            "cmd+v",
            "cmd+w",
            "cmd+x",
            "cmd+z",
            "cmd+shift+z",
            "cmd+ctrl+f",
        ],
    ),
    (
        "the mail editor",
        &[
            "cmd+b",
            "cmd+e",
            "cmd+i",
            "cmd+u",
            "cmd+y",
            "cmd+shift+b",
            "cmd+shift+s",
            "cmd+shift+7",
            "cmd+shift+8",
            "cmd+shift+9",
        ],
    ),
    (
        "macOS",
        &[
            "cmd+shift+3",
            "cmd+shift+4",
            "cmd+shift+5",
            "cmd+shift+6",
            "cmd+ctrl+shift+3",
            "cmd+ctrl+shift+4",
            "cmd+shift+q",
            "cmd+ctrl+q",
        ],
    ),
];

/// The key in one spelling. `cmd` is required, so a key is never text the
/// user types; `alt` is left out, because it changes the letter.
fn parse_key(text: &str) -> Result<String, String> {
    let bad = || {
        format!(
            "key {text:?} is not cmd, with ctrl or shift if you like, and one letter or digit, as in \"cmd+shift+t\""
        )
    };
    let lower = text.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let last = parts.pop().ok_or_else(bad)?;
    if last.len() != 1 || !last.as_bytes()[0].is_ascii_alphanumeric() {
        return Err(bad());
    }
    let mut key = String::new();
    for name in ["cmd", "ctrl", "shift"] {
        if let Some(at) = parts.iter().position(|p| *p == name) {
            parts.remove(at);
            key.push_str(name);
            key.push('+');
        }
    }
    // Something unknown, or the same one twice.
    if !parts.is_empty() || !key.starts_with("cmd+") {
        return Err(bad());
    }
    key.push_str(last);
    match TAKEN.iter().find(|(_, keys)| keys.contains(&key.as_str())) {
        Some((owner, _)) => Err(format!("key {key} is already used by {owner}")),
        None => Ok(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry with `extra` lines.
    fn entry(id: &str, extra: &str) -> String {
        format!("[[command]]\nid = {id:?}\ntitle = \"T\"\nprogram = \"/bin/cat\"\n{extra}\n")
    }

    /// The only problem of a file whose last entry is good.
    fn problem(bad: &str) -> String {
        let list = parse(&format!("{bad}\n{}", entry("good", "")));
        assert_eq!(list.commands.len(), 1, "{list:?}");
        assert_eq!(list.commands[0].id, "good");
        assert_eq!(list.problems.len(), 1, "{list:?}");
        list.problems.into_iter().next().unwrap()
    }

    #[test]
    fn a_full_and_a_short_entry_are_read() {
        let list = parse(
            r#"
            [[command]]
            id = "make-task"
            title = "Make a task"
            key = "Shift + CMD + t"
            program = "/usr/bin/shortcuts"
            args = ["run", "Görev 👨‍👩‍👧", "--input-path", "-"]
            input = "text"

            [[command]]
            id = "count"
            title = "Count"
            program = "/usr/bin/wc"
            "#,
        );
        assert_eq!(list.problems, Vec::<String>::new());
        let [task, count] = &list.commands[..] else {
            panic!("{list:?}")
        };
        assert_eq!(task.key.as_deref(), Some("cmd+shift+t"));
        assert_eq!(task.args[1], "Görev 👨‍👩‍👧");
        assert_eq!(task.input, Input::Text);
        assert_eq!((count.key.as_ref(), count.args.len()), (None, 0));
        assert_eq!(count.input, Input::Json);
    }

    #[test]
    fn a_bad_entry_is_named_and_does_not_hide_the_others() {
        for (bad, expected) in [
            (entry("a", "shell = true"), "unknown field `shell`"),
            (entry("a", "args = \"-l\""), "expected a sequence"),
            (entry("a", "input = \"html\""), "unknown variant `html`"),
            (entry("a", "key = \"cmd+k\""), "used by the search field"),
            (entry("Not Good", ""), "id must be"),
            (entry("", ""), "id must be"),
            (
                "[[command]]\nid = \"a\"\ntitle = \"T\"".to_owned(),
                "missing field `program`",
            ),
        ] {
            let p = problem(&bad);
            assert!(p.starts_with("command 1"), "{p}");
            assert!(p.contains(expected), "{p}");
        }
        assert!(problem(&entry("a", "x = 1")).starts_with("command 1 (\"a\")"));
    }

    #[test]
    fn the_program_must_be_a_full_path() {
        for program in ["cat", "./cat", "~/bin/x", "", "/usr/bin/../../tmp/x"] {
            let p = problem(&format!(
                "[[command]]\nid = \"a\"\ntitle = \"T\"\nprogram = {program:?}"
            ));
            assert!(p.contains("full path"), "{p}");
        }
    }

    #[test]
    fn text_that_would_mislead_the_consent_dialog_is_refused() {
        for text in ["a\\nb", "a\\u0000b", "a\\u202Eb", "a\\u200Bb", "a\\u2028b"] {
            let p = problem(&entry("a", &format!("args = [\"{text}\"]")));
            assert!(p.contains("invisible"), "{p}");
            let title =
                format!("[[command]]\nid = \"a\"\ntitle = \"{text}\"\nprogram = \"/bin/cat\"");
            assert!(problem(&title).contains("invisible"));
        }
        for title in [" ".to_owned(), "x".repeat(MAX_TITLE + 1)] {
            let p = problem(&format!(
                "[[command]]\nid = \"a\"\ntitle = {title:?}\nprogram = \"/bin/cat\""
            ));
            assert!(p.contains("title must"), "{p}");
        }
    }

    #[test]
    fn the_first_of_two_equal_ids_or_keys_stays() {
        let two = format!("{}{}", entry("a", ""), entry("a", "args = [\"2\"]"));
        let list = parse(&two);
        assert_eq!(list.commands.len(), 1);
        assert!(list.commands[0].args.is_empty());
        assert!(list.problems[0].contains("command 2"));
        assert!(list.problems[0].contains("same id"));

        let two = format!(
            "{}{}",
            entry("a", "key = \"cmd+shift+t\""),
            entry("b", "key = \"shift+cmd+T\"")
        );
        let list = parse(&two);
        assert_eq!(list.commands.len(), 1);
        assert_eq!(
            list.problems,
            ["command 2 (\"b\"): key cmd+shift+t already starts \"a\""]
        );
    }

    #[test]
    fn keys_are_checked() {
        assert_eq!(parse_key("cmd+1").as_deref(), Ok("cmd+1"));
        assert_eq!(
            parse_key("shift+ctrl+cmd+R").as_deref(),
            Ok("cmd+ctrl+shift+r")
        );
        for bad in [
            "",
            "t",
            "shift+t",
            "ctrl+t",
            "cmd",
            "cmd+",
            "cmd++",
            "cmd+,",
            "cmd+enter",
            "cmd+cmd+t",
            "cmd+alt+t",
            "cmd+t+shift",
            "cmd+ş",
        ] {
            assert!(parse_key(bad).unwrap_err().contains("is not cmd"), "{bad}");
        }
        for (_, keys) in TAKEN {
            for key in *keys {
                let e = parse_key(key).unwrap_err();
                assert!(e.contains("already used"), "{e}");
            }
        }
    }

    #[test]
    fn problems_of_the_whole_file_are_told() {
        let list = parse("[[command]]\nid = \"a\ntitle = 1");
        assert!(list.commands.is_empty());
        assert!(
            list.problems[0].starts_with("commands.toml, line 2:"),
            "{list:?}"
        );
        assert!(problem("run_on_new_mail = true").contains("unknown entry"));
        let list = parse("[command]\nid = \"a\"");
        assert!(list.problems[0].contains("[[command]]"), "{list:?}");
        assert_eq!(parse(""), List::default());
    }

    #[test]
    fn a_refused_file_gives_no_commands() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), List::default());
        let file = dir.path().join(FILE);
        std::fs::write(&file, entry("a", "")).unwrap();
        assert_eq!(load(dir.path()).commands.len(), 1);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        let list = load(dir.path());
        assert!(list.commands.is_empty());
        assert!(list.problems[0].contains("other users"));
    }
}
