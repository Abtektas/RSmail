# Customising Roligmail

Two files add your own commands and colours. Both are optional and live in
Roligmail's data folder, `~/Library/Application Support/mailclient/`, on Linux `~/.local/share/mailclient/`.

Roligmail reads them again whenever its window comes to the front. **Settings**
has a button for the folder and lists every mistake.

Roligmail reads a file only if it is a regular file that belongs to you and that
nobody else can change. A symbolic link is refused, also for the folder. If
Roligmail says that other users can change the file, run `chmod go-w` on it.

## commands.toml

A command is a program of yours, or an Apple Shortcut, that you start on the
open mail: with its key, from the **Commands** menu, or from the list of
commands (⇧⌘P). In a conversation
that is the newest mail that is unfolded.

```toml
[[command]]
id = "count-words"
title = "Count words"
key = "cmd+shift+u"
program = "/usr/bin/wc"
args = ["-w"]
input = "text"

[[command]]
id = "make-task"
title = "Make a task"
program = "/usr/bin/shortcuts"
args = ["run", "Mail to task", "--input-path", "-"]
```

| Field | Needed | Meaning |
|---|---|---|
| `id` | yes | 1 to 40 of `a-z`, `0-9` and `-`; only once in the file |
| `title` | yes | What the window shows, up to 60 characters |
| `program` | yes | Full path, starting with `/`; `~` and `..` are not allowed |
| `args` | no | Fixed arguments, each its own text |
| `key` | no | `cmd`, with `ctrl` or `shift` if you like, and a letter or digit. On Linux, `cmd` is Ctrl and `ctrl` is Alt |
| `input` | no | `"json"` (default) or `"text"` |

An entry with a mistake is reported and left out; the others still work. That
includes an unknown field, a key that Roligmail or macOS already uses, and an id
or key that an entry further up has. A mistake in the TOML itself, such as a
missing quote, stops the whole file.

### What the program gets

The mail arrives on standard input, in UTF-8, and nowhere else.

With `input = "text"` it is the text of the mail and nothing more. With
`input = "json"` it is one line:

```json
{"version":1,"from":{"name":"Shop","address":"shop@example.com"},"to":["me@example.com"],"cc":[],"date":1766000000,"subject":"Hello","text":"…"}
```

`from.name` can be `null`, and `from.address` is the whole `From:` line when that
line does not clearly name one address. `date` is in Unix seconds. New fields may be added;
`version` changes only if a field changes its meaning or goes away.

**Treat the mail as hostile.** A stranger wrote it. Do not put its text into a
shell command, a file name or a script.

### How it runs

- Only when you start it. A mail, a rule or a sync never does.
- Without a shell: `$HOME`, `*`, `|` and quotes in `args` have no meaning.
- In the folder `/`, with only `HOME`, `USER`, `LOGNAME`, `TMPDIR`, `LANG` and
  `PATH=/usr/bin:/bin:/usr/sbin:/sbin` set. Use full paths for anything else,
  such as programs from Homebrew.
- For at most 60 seconds and with at most 1 MB of output. Then Roligmail ends the
  program and what it started. Helpers still running after the program itself
  has ended are ended too.
- One command at a time.

What the program writes to standard output is shown as plain text. If it ends
with an error, Roligmail shows that along with its standard error.

### Consent

Before a command runs for the first time, Roligmail shows the program and its
arguments and asks. **A command can do anything you can do, and can pass the
mail on.** Agree only if you know what the program does.

Any change to an entry asks again. A change inside the program file does not:
Roligmail knows the entry, not what the program contains. It does refuse a
program file that other users can change.

Your answers are in `command-consent.json` in the same folder. Delete that file
to be asked again for every command.

## theme.toml

Colours for the light and the dark look, and sizes for both.

```toml
[light]
acc = "#0b5fcc"
bg = "#fffdf8"

[dark]
acc = "#5aa2ff"

[sizes]
list-width = 420
reading-width = 820
```

A colour is always `#` and six hex digits. Names, web addresses and CSS are not
accepted. Leave out what you do not want to change.

| Colours | Used for |
|---|---|
| `bg`, `side`, `list`, `card`, `field` | Backgrounds: mail, sidebar, list, boxes, input fields |
| `ink`, `ink2`, `mute` | Text, from strongest to faintest |
| `line`, `hover`, `sel` | Lines, the row under the pointer, the selected row |
| `acc`, `onacc`, `accbg`, `accink` | Accent, text on it, its pale background and the text on that |
| `hit`, `hitink` | Search hits and the text in them |
| `warn`, `warnbg` | Warnings and their background |
| `star` | The star of a mail |

| Size in pixels | From | To |
|---|---|---|
| `list-width`: widest the list gets | 300 | 560 |
| `reading-width`: widest a mail gets, unless Mail width is Full width in the settings | 480 | 1200 |

One mistake and Roligmail keeps its own look, with a message on what is wrong.
Text size, row density and full width are in the settings, not here. A mail
keeps its own text colours, so keep `bg` light in `[light]` and dark in `[dark]`.
