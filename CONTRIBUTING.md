# Contributing to Roligmail

Bug reports, feature ideas and pull requests are welcome.

Report security vulnerabilities privately, as described in
[SECURITY.md](SECURITY.md), never in a public issue.

## What to work on

- [Open work](docs/roadmap.md#open-work): what is being built, planned and wanted,
  and small jobs to start with.
- [Status](README.md#status): what is not tested, what is missing and the known
  problems. Trying something on the "Not tested" list and reporting the result
  helps too.

Open an issue before a larger change, so that nobody does the work twice.

## Requirements

- macOS or Linux. CI runs the Rust checks on both. Translation and summaries
  exist on macOS only, and the tests of what needs them are ignored on Linux.
  Bringing both to Linux is [planned](docs/f6-local-llm.md#linux-translation-and-summaries)
  and open to contributors.
- Rust, current stable, with `rustfmt` and `clippy`.
- On macOS: Xcode 26 or later, or its Command Line Tools: `crates/apple-bridge` compiles
  a small Swift library against the macOS 26 SDK. The result still starts on
  older systems.
- On Linux: WebKitGTK 4.1, the tray library and librsvg. On Debian and Ubuntu:
  `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`.
  The tests of encrypted mail also need `openssl` and `softhsm2`; without them they do nothing.
- For the desktop app: npm and Node.js 22 (22.22.2 or later), 24 (24.15 or
  later) or 26 and later. The test dependencies set these versions.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/core` | Sync, storage, search and mail parsing; no UI dependency |
| `crates/apple-bridge` | On-device translation and language detection of macOS; answers "unsupported" elsewhere |
| `apps/mailctl` | Command-line interface to the core |
| `apps/mcp` | Read-only MCP server over the synced mail |
| `apps/desktop` | Svelte frontend of the desktop app |
| `apps/desktop/src-tauri` | Tauri backend of the desktop app |
| `docs` | Design document, roadmap, a plan for each phase and guides |
| `scripts` | Building, signing and releasing the app |

## Set up a Google OAuth client

Building and the default tests need no Google account. The app can sign in with
an app password (see [Signing in](README.md#signing-in)). `mailctl login` and
"Sign in with Google" need an OAuth client; Roligmail ships none, so create your
own by following
[docs/setup-gcp.md](docs/setup-gcp.md). The desktop app reads it from
`~/.config/mailclient/client_secret.json`. Keep that file out of the repository.

## Build and run

Run `mailctl` from the repository root:

```sh
cargo run -p mailctl -- login --client ~/.config/mailclient/client_secret.json
cargo run -p mailctl -- sync
```

`sync` keeps running until you press Ctrl-C.

Run the desktop app in development mode:

```sh
cd apps/desktop
npm ci
npm run tauri dev
```

To work on the window alone, open it in a browser with made-up mail. This needs
no Rust, no account and no Mac:

```sh
cd apps/desktop
npm run mock   # then open http://localhost:1430/preview/
```

`mailctl` and the app share one local mailbox in `~/Library/Application Support/mailclient/`,
on Linux in `~/.local/share/mailclient/`.
Actions such as archive and delete change the real Gmail account, so consider
using a test account.

`cargo run` and `tauri dev` sign the binary with your first valid "Apple
Development" identity, or with the one in `ROLIGMAIL_SIGNING_IDENTITY`. Without an
identity they run unsigned, and macOS may ask for Keychain access again after
a rebuild.

To build a release `Roligmail.app`, run `npm ci` in `apps/desktop` once, then run
this from the repository root:

```sh
sh scripts/build-app.sh
```

On Linux, `npm run tauri build -- --bundles deb` in `apps/desktop` makes a package
for Debian and Ubuntu in `target/release/bundle/deb/`.

## Logs

The app writes one log file a day to `~/Library/Logs/Roligmail/`, on Linux to
`~/.local/state/Roligmail/`. Set `ROLIGMAIL_LOG`
to `off`, `error`, `warn`, `debug` or `trace` to change the level from `info`.

Users may share these files. Log only counts, ids, durations and error classes
(`CoreError::class`), never the text of an error, a mail or an address.
`crates/core/tests/log_redaction.rs` checks this for sync and sending.

## Checks

CI runs these commands on every pull request. Run them from the repository root
before you push:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI also scans the commits for secrets with gitleaks.

CI runs the frontend checks too. If you change `apps/desktop`, run them before you
push:

```sh
cd apps/desktop
npm ci
npm run check
npm test
npm run build
```

Some Rust tests are marked `#[ignore]` because they use the real Keychain or a
real Gmail account. You do not need them for a pull request. Do not run
`cargo test -- --ignored` without reading `crates/core/tests/live.rs` first:
some of those tests change mail in the account.

## Pull requests

- Branch from `main` and keep each pull request to one topic.
- Add or update tests when behaviour changes.
- Explain what changed and why, and how you tested it.
- Never include credentials, tokens, real mail or personal data in code, test
  fixtures, commits, logs or screenshots.

## License

Roligmail is licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at
the user's option. Unless you explicitly state otherwise, any contribution you
intentionally submit for inclusion in Roligmail, as defined in the Apache-2.0
license, is dual licensed as above, without any additional terms or conditions.
