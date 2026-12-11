# RSmail

A fast, quiet Gmail desktop client for macOS, written in Rust.

No ads, no clutter: mail is synced over IMAP into a local SQLite database,
so reading, searching and moving between messages never waits on the network.

> **Status:** early development. The headless core (sync, storage, search)
> is being built first; there is no UI yet.

## Design

- One Rust `core` crate with no UI dependency; a Tauri v2 app on top later.
- Gmail over IMAP (`[Gmail]/All Mail` only), keyed by `X-GM-MSGID`, threads
  by `X-GM-THRID`, labels by `X-GM-LABELS`.
- SQLite (WAL) with FTS5 full-text search, including Turkish-aware
  normalisation.
- Raw messages stored zstd-compressed in a content-addressed blob store.
- OAuth 2.0 installed-app flow with PKCE; the refresh token lives in the
  macOS Keychain, never on disk in plain text.

Details: [design document](docs/2026-12-10-gmail-client-design.md) (Turkish),
[roadmap](docs/roadmap.md), [spike results](docs/spike-results.md).

## Building

```sh
cargo test --workspace
```

## Trying it: `mailctl`

Until the desktop app exists, the core is driven by a small CLI.
Talking to a real account needs your own Google Cloud OAuth client
("Desktop app" type); see [docs/setup-gcp.md](docs/setup-gcp.md).

```sh
cargo run -p mailctl -- login --client ~/.config/mailclient/client_secret.json --email you@gmail.com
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

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
