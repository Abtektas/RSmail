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

## Public release (before making the repo public)

- All docs in English.
- No credentials, personal data or real mail in the repo or its history (`gitleaks` in CI). The test corpus is synthetic only.
- README with setup (own GCP client), LICENSE (MIT OR Apache-2.0), SECURITY.md.
- GitHub Actions: `cargo fmt --check`, `clippy -D warnings`, `cargo test` on macOS, secret scan.
- Releases that update the app: `scripts/release.sh`, see [Updates](../README.md#updates). Written, not used yet. Open: a Developer ID certificate.
