# Roadmap

Design: [2026-12-10-gmail-client-design.md](2026-12-10-gmail-client-design.md). Durations are rough estimates for one person working part-time.

| Phase | Deliverable | Exit criterion | Plan | Duration |
|---|---|---|---|---|
| **F0 Spikes** | `spikes/imap_probe`, `spikes/tauri_render`, `docs/spike-results.md` | S1–S8 answered, design updated | plan | 1 week |
| **F1a Core (headless)** | `crates/core` + `mailctl` command-line tool | `mailctl sync` syncs a real account, `list/show/search` work correctly, new mail shows up within 10 s via IDLE | plan | 3–4 weeks |
| F1b Reader UI | Tauri shell, thread list, message view, `mail://` scheme, attachments, search | Usable for reading instead of Gmail web | plan, acceptance | 3 weeks |
| F2 Actions | Op queue, archive, delete, spam, read/unread, undo (star, labels and shortcuts dropped) | The inbox can be managed | plan, acceptance | 2 weeks |
| F3a Compose and send | TipTap, MIME generation, attachments, local drafts, outbox, 10 s undo | Mail can be sent, is never lost and never goes out twice | plan, acceptance | 3 weeks |
| F3b Gmail drafts | Syncing drafts with Gmail Drafts, pasted inline images | A draft started on the phone can be edited in Roligmail | [design](f3b-gmail-drafts.md), acceptance open | 1 week |
| F4 Daily use | Notifications, tray, autostart, diagnostics screen, polish | Gmail web stays closed for 1 week | separate plan | 2 weeks |
| F5 MCP | `apps/mcp`, read-only tools | Claude can search and read mail | separate plan | 1 week |
| F6 Local LLM | `core::ai`, summaries, classification, embedding search | The UI never waits for the LLM | [note](f6-local-llm.md); on Linux [planned](f6-local-llm.md#linux-translation-and-summaries), with translation | 2 weeks |
| F7 Multiple accounts | Per-account sync, unified inbox | Two real accounts in daily use side by side | [plan](f7-accounts.md) | 1–2 weeks |

Hardening before F3 (2026-12-14): plan, results.

Rule: every phase starts with its own plan. Plans are written from the actual results of the previous phase.

## Open work

As of 2026-12-25, for contributors and for agents that work on the code. What is not tested and what is known to be wrong stands in the [Status](../README.md#status) of the README and is not repeated here. To take something up, open an issue first, so that nobody does the work twice. When something is finished, take it out here and correct the Status.

### Being built now

| What | State |
|---|---|
| S/MIME: read, sign and encrypt mail with a key on a smart card (PKCS#11, for example OpenSC) | [Pull request 72](https://github.com/Abtektas/Roligmail/pull/72) |
| A Linux package to download | CI builds a `.deb`; none is published |

### Planned

| What | Where to read on |
|---|---|
| One inbox and one search for all accounts | [F7, step 4](f7-accounts.md#steps) |
| MCP server and `mailctl` for all accounts, not only the first | [F7, step 5](f7-accounts.md#steps) |
| Translation and summaries on Linux, with a model on the user's own computer | [F6](f6-local-llm.md#linux-translation-and-summaries) |
| Measuring the summaries again with new mails, before a release | [F6](f6-local-llm.md#first-version-on-the-mac) |
| Sorting mail into categories and search by meaning, with a local model. Models were measured; nothing is built | [Design §13](2026-12-10-gmail-client-design.md#13-extension-points-built-today-used-later) |
| Removing Roligmail's own old draft versions from Gmail's Trash. Test T6 has to pass first | [F3b §10](f3b-gmail-drafts.md#10-what-is-left) |
| The first release, and with it the first real update of an installed Mac app | `scripts/release.sh`, which has never run; [Updates](../README.md#updates) |
| A signed and notarised Mac download | Needs a Developer ID certificate, which the maintainer decides on |

### Wanted, without a plan

- Labels: show, set and create them. The core already syncs and stores Gmail's labels; the window does not show them.
- Filters that sort new mail.
- Microsoft 365: mails of more than 3 MB, which need an upload session of Microsoft Graph (`MAX_MIME` in `crates/core/src/microsoft/mod.rs`), and shared mailboxes.
- Choosing another sender address of the same account.
- Sending at a set time, making pasted images smaller, and editing tables in a mail.
- Windows, and mail servers other than Gmail and Microsoft 365.
- The window in other languages. Most of its texts are in `apps/desktop/src/lib/strings.ts`; those of the menus and notifications are in `apps/desktop/src-tauri/src`.

### Small jobs to start with

- Close or mark the open mail when it was removed on another device: `update()` in `apps/desktop/src/lib/ThreadView.svelte` does not check for that.
- Hide the Promotions tab for a Microsoft 365 account: `apps/desktop/src/lib/ThreadList.svelte`.
- Say so when a search uses a word that Exchange does not know, instead of showing no hits: `kql()` in `crates/core/src/microsoft/mod.rs`.
- The bug report form asks for a macOS version only, but Roligmail runs on Linux too: `.github/ISSUE_TEMPLATE/bug_report.yml`.

## Public release (before making the repo public)

- All docs in English.
- No credentials, personal data or real mail in the repo or its history (`gitleaks` in CI). The test corpus is synthetic only.
- README with setup (own GCP client), LICENSE (MIT OR Apache-2.0), SECURITY.md.
- GitHub Actions: `cargo fmt --check`, `clippy -D warnings`, `cargo test` on macOS, secret scan.
- Releases that update the app: `scripts/release.sh`, see [Updates](../README.md#updates). Written, not used yet. Open: a Developer ID certificate.
