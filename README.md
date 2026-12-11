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

Talking to a real account needs your own Google Cloud OAuth client; see
[docs/setup-gcp.md](docs/setup-gcp.md). Credentials are read from
`~/.config/mailclient/` and are never part of this repository.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
