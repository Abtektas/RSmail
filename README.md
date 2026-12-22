# RSmail

A fast, quiet Gmail desktop client for macOS, written in Rust.

No ads, no clutter: mail is synced over IMAP into a local SQLite database,
so reading, searching and moving between messages never waits on the network.

> **Status:** early development. A desktop app for reading and triaging mail
> works; composing and sending are not on `main` yet.

## Features

- Sign in with Google (OAuth); background sync over IMAP with IDLE, plus a
  sync health indicator.
- Inbox (Primary and Promotions), Sent, All Mail, Spam and Trash views.
- Thread view with sanitised HTML or plain text; remote images blocked until
  allowed, per message or per sender.
- Warning when a link's text and target differ.
- Open and save attachments, with a warning for executable files.
- Search on this Mac with highlighting, and Gmail server search.
- Archive, delete, spam, restore, delete forever and read/unread, with undo.
- Keyboard navigation in lists (`j`/`k`, arrows, Enter).
- `mailctl`, a command-line interface to the core.

## Design

- One Rust `core` crate with no UI dependency; a Tauri v2 app on top.
- Gmail over IMAP (`[Gmail]/All Mail` only), keyed by `X-GM-MSGID`, threads
  by `X-GM-THRID`, labels by `X-GM-LABELS`.
- SQLite (WAL) with FTS5 full-text search, including Turkish-aware
  normalisation.
- Raw messages stored zstd-compressed in a content-addressed blob store.
- OAuth 2.0 installed-app flow with PKCE; the refresh token lives in the
  macOS Keychain, never on disk in plain text.

Details: [design document](docs/2026-12-10-gmail-client-design.md),
[roadmap](docs/roadmap.md), [spike results](docs/spike-results.md).

## Building

```sh
cargo test --workspace
(cd apps/desktop && npm ci && npm test)
sh scripts/build-app.sh   # signed RSmail.app; needs a code-signing identity
```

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

The refresh token is kept in the macOS Keychain (service `mailclient`).
Mail data lives in `~/Library/Application Support/mailclient/`. Neither is
ever part of this repository.

## License

MIT OR Apache-2.0: licensed under either the [MIT license](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option.
