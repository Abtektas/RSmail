# Roligmail

A fast, quiet desktop client for Gmail and Microsoft 365 on macOS and Linux,
written in Rust.

No ads, no clutter: mail is synced into a local SQLite database,
so reading, searching and moving between messages never waits on the network.

> **Status:** early development, used by one person on one Mac. Reading,
> triaging, writing and sending work. Download: [Installing](#installing). What is
> tested, missing and known to be wrong: [Status](#status). What comes next:
> [Open work](docs/roadmap.md#open-work).

## Features

- Gmail over IMAP, with an app password or Google sign-in (OAuth), and
  Microsoft 365 over Microsoft Graph, with Microsoft Entra ID. Background sync
  and a sync health indicator.
- Inbox (Primary and Promotions), Starred, Sent, All Mail, Spam and Trash
  views. The Inbox can show only unread mail.
- Thread view with sanitised HTML or plain text; remote images blocked until
  allowed, per message or per sender.
- Warning when a link's text and target differ.
- Open and save attachments, with a warning for executable files.
- Search on this Mac with highlighting, and the search of the mail server.
- Archive, delete, spam, restore, delete forever, read/unread and stars, with
  undo.
- Write, reply and forward with formatting, attachments and inline images; undo
  a send for 5 to 30 seconds. Drafts sync with the mail server.
- S/MIME: signatures are checked, and on Linux encrypted mail is read and
  written with a smart card, over a PKCS#11 library such as the one of OpenSC.
- Notifications for new mail, a menu bar icon with the unread count, and start
  at login.
- Keyboard navigation in lists (`j`/`k`, arrows, Enter).
- Translation of a mail on the Mac itself, with the translator of macOS 26 or
  later; the text is never sent anywhere.
- A summary in one or two sentences over a longer mail in English, Norwegian or
  Turkish, made on the Mac with Apple Intelligence. It can be wrong, and can be
  turned off.
- Settings with every option in one place.
- One-click updates in released versions, signed by the maintainer, see
  [Updates](#updates).
- A list of commands (⇧⌘P), your own programs and Apple Shortcuts as commands,
  and your own colours: [docs/customising.md](docs/customising.md).
- `mailctl`, a command-line interface to the core.
- `roligmail-mcp`, a read-only MCP server, so Claude can search and read the
  synced mail.

## Status

As of 2026-12-25. This list is kept by hand; correct it when something changes.
Planned features and jobs to pick up are in the roadmap, under
[Open work](docs/roadmap.md#open-work).

### Tested

| What | How |
|---|---|
| Core, app and window code | Automated tests with made-up mail, in CI on every pull request. Tests that need WebKit, the Keychain or a real account are run by hand |
| Sync, search, reading | In use with a real mailbox of about 50,000 mails |
| Archive, delete, spam, undo | By hand on a real account, when they were built |
| Stars | By hand on a real account on 2026-12-25: set and removed in the list and in an open mail, and undone; Gmail had each change |
| Sending, with undo | By hand on a real account: undo when it was built (2026-12-14); a mail to the own address with an undo time of 30 seconds, from the installed app, on 2026-12-24 |
| Forwarding | One mail with 4 inline images and a file, to the own address, on 2026-12-25: all arrived unchanged, with the colours and layout of the original. See the known problems |
| Uploading, replacing and removing a draft | Once on a real account. The later fixes have automated tests only |
| Sign-in with an app password | Real account, also after a restart |
| Notifications | Real account, before the app was renamed. Not since |
| Open at login | After a restart of the Mac on 2026-12-25: the app opened by itself and synced; mails and drafts were intact |
| Translation | Turkish and Norwegian to English in the built app |
| MCP server while the app is syncing | About 850 calls on a real mailbox during a full sync of 37 seconds, on 2026-12-25: no errors |
| Summaries | 45 real mails: 40 had the right sender and main point, 5 had a wrong fact |
| Linux | The built app on Ubuntu 24.04 (X11) with made-up mail, on 2026-12-25: reading a hostile mail without a request to its server, saving a draft on quit, a notification and a click on it, open at login, dark theme; the sign-in store with GNOME Keyring |
| S/MIME | Automated tests on Linux with a card made of software (SoftHSM), against OpenSSL in both directions: encryption with AES (CBC, GCM) and 3DES, RSA keys, signatures that are good, changed or of someone else. The built app on Ubuntu 24.04 opened an encrypted mail with that card and its PIN on 2026-12-25 |

### Not tested

- Microsoft 365 with a real account: everything about it ran against a made-up
  server only. How long the first sync of a large mailbox takes is not known.
- S/MIME with a real card, a reader or the library of OpenSC, a reader with its
  own keys for the PIN, and mail from or to Outlook.
- Linux: sign-in, sync and sending with a real account, attachments, Wayland, a
  tray in GNOME or KDE, KWallet, waking from sleep, an ARM computer, and other
  distributions than Ubuntu 24.04.
- Several accounts: no second real account was tried yet, nor the Keychain with
  two. Adding, switching and removing an account, choosing the sender of a new
  mail, the account in a notification and the settings of each account have
  automated tests with made-up mail only.
- The built Mac app since the work on Linux and Microsoft 365: on macOS the
  automated tests ran, and the app of release 0.1.0 started.
- Whether the fix for quiet Gmail connections stops the dropped connections seen
  on one network. The log would say `IDLE connection failed`.
- VoiceOver by ear, and the window's place with an external display.
- A star set in Gmail that shows up here.
- Sending after a sign-in with an app password.
- Dropping a file on the composer, and "Sign in again" with a real account.
- Editing a synced draft on a phone.
- An Apple Shortcut as a command.
- Notifications since the app was renamed, and waking after a long sleep.
- Updates: checking, downloading and replacing have automated tests, and the Linux
  app found a newer version on a local test server on 2026-12-25. No installed Mac
  app has replaced itself yet: 0.1.0 is the first release.
- Another person's Mac or account, an Intel Mac, and macOS versions other than
  the developer's.

### Missing

- A notarised download for the Mac: macOS blocks the first start. Nor is there one
  for Macs with an Intel chip.
- With several accounts: one inbox and one search for all. See the
  [plan](docs/f7-accounts.md).
- Microsoft 365: mails and drafts of more than 3 MB, with their attachments, do
  not go out. New mail is looked for every 20 seconds. Shared mailboxes, and an
  app registration that every organisation can use.
- S/MIME: cards with elliptic-curve keys, certificates from a company directory,
  a check whether a certificate was revoked, smart cards on macOS, and search in
  encrypted mail. What was decrypted stays in memory only, so the card is needed
  again after a restart.
- Labels, and filters like those of Gmail that sort new mail.
- Sending from another address of the same account ("Send mail as" in Gmail). Only
  a draft that was started in Gmail with such an address keeps it.
- The window in other languages than English.
- Windows, and Linux packages other than the `.deb`. On Linux there are no translations and
  summaries: macOS makes them. A local model is
  [planned](docs/f6-local-llm.md#linux-translation-and-summaries) for them; help is
  welcome.
- A one-week trial without Gmail in the browser, the exit criterion of F4 in the
  [roadmap](docs/roadmap.md).
- An independent security review. The results of one automated scan were checked
  by hand, by the developer only. Please report problems as
  [SECURITY.md](SECURITY.md) says.

### Known problems

- A crash, a force quit or a power cut can lose the last 2 seconds of typing. A
  normal quit saves them first.
- A forwarded or quoted mail can look simpler than the original: styles from its
  `<style>` elements and background pictures from other servers are left out, and
  without its background picture a mail also loses its colours. In 10 of 1,184
  real mails a few words, such as the label of a button, became hard to read.
- A mail with colours of its own is always shown light, also in the dark theme and
  if it has dark colours too.
- The draft of an encrypted mail is kept on this computer only, but not encrypted.
  If its draft was synced before "Encrypt" was chosen, that copy goes to the
  Trash of the mail server.
- If the open mail is removed on another device, it stays in the reading pane while
  the list goes on to its neighbour.
- Microsoft 365: the Promotions tab is there but always empty, as Exchange has no
  such category. A search with a word that only Gmail knows, such as `label:` or
  `older_than:`, finds nothing.
- Mail texts are downloaded in the background up to 2 GB a day for each account, so
  a larger mailbox needs more than one day until all of it can be searched here.
- If Roligmail is also in the macOS list of apps to open at login, for example
  through the Dock menu, its window opens at login.
- Seen once and not explained: on 2026-12-25 the app closed about 50 seconds after
  the first start of a new version, without a crash report. It may have been a
  normal quit.
- Every replaced version of a synced draft stays in Gmail's Trash for 30 days.
- The notice that a quoted mail can hold text you did not see also appears for
  harmless mail, such as a newsletter with a hidden preview line. It does not
  come back when a saved draft is opened again.
- A summary leaves out text over a background picture, so it can be incomplete.
- "Delete forever" also deletes the mail's file on this Mac, at the next sync.
  A file that you attached to a draft goes about a day after the draft was sent
  or deleted; copies left by versions before 2026-12-25 stay. `mail.db.bak` can
  still hold the subject and first words of a mail that was deleted later.
- The MCP server warns when the body it gives has words that the HTML does not
  have or hides. It knows the usual ways to hide text, not all of them: tiny
  letters and letters in the colour of the background are not noticed.
- The MCP server and `mailctl` read the first account only. If it is removed, they
  find no mail, also if there is another account.
- A newer version upgrades the database, and older versions cannot open it then.
  Roligmail keeps a copy from before the upgrade as `mail.db.bak`.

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

## Installing

Take the file for your system from the
[newest release](https://github.com/Abtektas/Roligmail/releases/latest).

**Mac with an Apple chip.** Open `Roligmail-macos-arm64.zip`, move Roligmail to the
Applications folder and open it. macOS blocks it, because it is not notarised by
Apple: choose **Open Anyway** in System Settings → Privacy & Security.

**Ubuntu 24.04 or later, Debian 13 or later (amd64).**

```sh
sudo apt install ./Roligmail_*_amd64.deb
```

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

**With Microsoft 365.** This needs an app registration in Microsoft Entra ID,
which the administrator of the organisation may have to make or approve:

1. Entra admin centre → App registrations → New registration. Choose the
   accounts that may sign in.
2. Under Authentication, add the platform "Mobile and desktop applications" with
   the redirect URI `http://localhost`.
3. Under API permissions, add the delegated permissions `Mail.ReadWrite`,
   `Mail.Send`, `User.Read` and `offline_access` of Microsoft Graph.
4. In Roligmail, choose "Use Microsoft 365" and enter the application (client)
   ID and, for a registration of one organisation, the tenant ID.

There is no client secret, and none of the ids is one. Archive moves a mail to
the Archive folder.

**More accounts.** Settings → Accounts adds and removes them; the sidebar switches
between them. Removing an account deletes its mail from this Mac, not from Gmail.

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
they are not distributed. An ad-hoc signature changes with every build, so
macOS may treat a rebuild as another app and ask again for notification and
Keychain access. In the [spike](docs/spike-results.md), an ad-hoc build also
got a wrong answer to its permission request.

The script uses `$ROLIGMAIL_SIGNING_IDENTITY` if it is set, else the first valid
"Apple Development" certificate in your keychain. A free one, created in Xcode,
is enough.

### Linux

What to install first is in [CONTRIBUTING.md](CONTRIBUTING.md#requirements).

```sh
(cd apps/desktop && npm ci && npm run tauri build -- --bundles deb)
```

For encrypted mail install OpenSC (`opensc`). Roligmail finds its library by
itself; another PKCS#11 library is chosen in Settings, Encryption.

The sign-in is kept by the Secret Service: GNOME Keyring, KWallet or another
program that offers it. Mail data lives in `~/.local/share/mailclient/`, logs in
`~/.local/state/Roligmail/`. Closing the window leaves Roligmail running, as on
macOS; start it again to see the window, or press Ctrl+Q to quit.

## Updates

A released version asks GitHub once a day for a newer one and offers it over the
mail list; Settings → General can turn that off or look at once. On macOS one
click downloads it, checks it, saves open drafts and restarts Roligmail. On Linux
the click opens the download page. The request holds nothing about you or your
mail.

Each release has a list of its files, signed with a key that only the maintainer
has. Roligmail accepts nothing else, and never an older version. The maintainer
makes a release with [`scripts/release.sh`](scripts/release.sh).

An app that you built yourself does not look for updates.

Until there is a Developer ID certificate, releases are signed without one. macOS
then blocks the first start of a download, and may ask again for Keychain and
notification access after each update.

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
