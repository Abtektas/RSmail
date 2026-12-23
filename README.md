# Roligmail

A fast, quiet Gmail desktop client for macOS, written in Rust.

No ads, no clutter: mail is synced over IMAP into a local SQLite database,
so reading, searching and moving between messages never waits on the network.

> **Status:** early development. A desktop app for reading and triaging mail
> works; composing and sending are not on `main` yet.

## Features

- Sign in with an app password or with Google (OAuth); background sync over
  IMAP with IDLE, plus a sync health indicator.
- Inbox (Primary and Promotions), Sent, All Mail, Spam and Trash views.
- Thread view with sanitised HTML or plain text; remote images blocked until
  allowed, per message or per sender.
- Warning when a link's text and target differ.
- Open and save attachments, with a warning for executable files.
- Search on this Mac with highlighting, and Gmail server search.
- Archive, delete, spam, restore, delete forever and read/unread, with undo.
- Keyboard navigation in lists (`j`/`k`, arrows, Enter).
- Translation of a mail on the Mac itself, with the translator of macOS 26 or
  later; the text is never sent anywhere.
- A summary in one or two sentences over a longer mail in English, Norwegian or
  Turkish, made on the Mac with Apple Intelligence. It can be wrong, and can be
  turned off.
- A list of commands (⇧⌘P), your own programs and Apple Shortcuts as commands,
  and your own colours: [docs/customising.md](docs/customising.md).
- `mailctl`, a command-line interface to the core.
- `roligmail-mcp`, a read-only MCP server, so Claude can search and read the
  synced mail.

## Design

- One Rust `core` crate with no UI dependency; a Tauri v2 app on top.
- Gmail over IMAP (`[Gmail]/All Mail` only), keyed by `X-GM-MSGID`, threads
  by `X-GM-THRID`, labels by `X-GM-LABELS`.
- SQLite (WAL) with FTS5 full-text search, including Turkish-aware
  normalisation.
- Raw messages stored zstd-compressed in a content-addressed blob store.
- App password, or OAuth 2.0 installed-app flow with PKCE; the password or the
  refresh token lives in the macOS Keychain, never on disk in plain text.

Details: [design document](docs/2026-12-10-gmail-client-design.md),
[roadmap](docs/roadmap.md), [spike results](docs/spike-results.md).

## Signing in

**With an app password.** This is the short way and needs no Google Cloud
project.

1. Turn on 2-Step Verification for your Google account, if it is off.
2. Create an app password at <https://myaccount.google.com/apppasswords>.
3. Enter your Gmail address and the 16 letters in Roligmail.

Google does not offer app passwords for every account; a work or school
account may not have them. An app password opens the whole mailbox, so treat it
like a password. Roligmail checks it with Gmail and then keeps it in the macOS
Keychain. You can revoke it on the same page at any time; changing your Google
password revokes it too. Roligmail then asks for a new one. Your normal Google
password does not work; Roligmail does not even send what is not 16 lowercase
letters.

**With Google.** This needs your own Google Cloud OAuth client; see
[docs/setup-gcp.md](docs/setup-gcp.md). The button appears when
`~/.config/mailclient/client_secret.json` exists.

Roligmail holds the mail of one account at a time.

## Building

```sh
cargo test --workspace
(cd apps/desktop && npm ci && npm test)
sh scripts/build-app.sh   # signed Roligmail.app; needs a code-signing identity
```

### Signing

`scripts/build-app.sh` puts the app in `target/release/bundle/macos/`. Run it
from `/Applications`: "Open at login" remembers where the app is.

Local builds are signed with one stable identity and are not notarised, because
nothing is distributed yet. An ad-hoc signature changes with every build, so
macOS may treat a rebuild as another app and ask again for notification and
Keychain access. In the [spike](docs/spike-results.md), an ad-hoc build also
got a wrong answer to its permission request.

The script uses `$ROLIGMAIL_SIGNING_IDENTITY` if it is set, else the first valid
"Apple Development" certificate in your keychain. A free one, created in Xcode,
is enough.

## Notifications

Roligmail notifies about new unread mail in Primary.

- They work only in the built app bundle. Under `tauri dev` they are off.
- macOS asks for permission once and remembers the answer. To change it later,
  use System Settings → Notifications → Roligmail.
- With the macOS setting "Show previews: Never", a banner shows only the app
  name. What a locked screen shows is also decided in System Settings.
- To keep sender and subject out of notifications whatever macOS does, turn off
  "Show sender and subject" in the menu bar menu.

## Trying it: `mailctl`

The core can also be driven by a small CLI.
Talking to a real account needs your own Google Cloud OAuth client
("Desktop app" type); see [docs/setup-gcp.md](docs/setup-gcp.md).

```sh
cargo run -p mailctl -- login --client ~/.config/mailclient/client_secret.json
cargo run -p mailctl -- sync            # keeps syncing; Ctrl-C to stop
cargo run -p mailctl -- list --view inbox --limit 20
cargo run -p mailctl -- show <thread-id>
cargo run -p mailctl -- search istanbul
cargo run -p mailctl -- health
```

The refresh token or app password is kept in the macOS Keychain (service
`mailclient`). `mailctl` also uses the sign-in made in the app.
Mail data lives in `~/Library/Application Support/mailclient/`. Neither is
ever part of this repository.

## MCP server

`roligmail-mcp` gives an MCP client three read-only tools: `search_mail`,
`read_thread` and `list_attachments`. It opens the database the app has synced,
read-only, and never writes, sends or uses the network. Tools, limits and the
threat model are in [docs/f5-mcp.md](docs/f5-mcp.md).

Mail you let a model read is sent to that model's provider, and a mail can try
to steer the model. Keep any tool that can send data out behind confirmation.

1. Sign in and sync with the app (or `mailctl`).
2. Build the server:

   ```sh
   cargo build --release -p roligmail-mcp
   ```

3. Register it with your client. For Claude Code, from the repository root:

   ```sh
   claude mcp add roligmail -- "$PWD/target/release/roligmail-mcp"
   ```

   For Claude Desktop, add this to `claude_desktop_config.json` with the full
   path to the binary, then restart the app:

   ```json
   { "mcpServers": { "roligmail": { "command": "/path/to/target/release/roligmail-mcp" } } }
   ```

Set `MAILCLIENT_DATA_DIR` if the data is not in
`~/Library/Application Support/mailclient`. After updating Roligmail, rebuild the
server: it refuses a database with another schema version.

## License

MIT OR Apache-2.0: licensed under either the [MIT license](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option.
