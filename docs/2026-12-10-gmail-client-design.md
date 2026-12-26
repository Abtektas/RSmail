# Gmail Desktop Client: Foundation and Core Analysis

Date: 2026-12-10. Status: the first design, kept as a record. Where the code went another way, the newer documents and the [Status](../README.md#status) are right.
Source tags: **[V]** verified from a primary source or a live test. **[T]** must be tested with a real account.

## 1. Goals and principles

A personal, open-source, macOS-first Gmail client. No ads, no cluttered UI.

Priorities, in order:

1. **Never miss mail.** No new message, action or send is ever lost silently.
2. **No latency.** Everything is shown instantly from local data. The network works in the background.
3. **Show mail and attachments without trouble.** HTML, images, attachments and odd MIME structures render correctly.
4. **A solid, flexible base.** MCP, a local LLM and multiple accounts can be added later without a rewrite.

Out of scope (MVP): MCP, LLM, calendar, contacts, mobile, non-Gmail providers, multi-account UI.

### 1.1 Why

The user is tired of the ads, clutter and distractions in Gmail web. The goal is a fast, plain client shaped around their own use.

The project will be open source. Others can set up their own installation, but the design is made for a single user.

### 1.2 Goals, non-goals, failure

**Goals (MVP):**
- One Gmail account.
- Reading: thread view, HTML and plain text, images and attachments.
- Primary and Promotions tabs as in Gmail, Spam in a separate view.
- Actions: archive, delete, label, star, mark as read.
- Rich-text composing, attachments, drafts, undo send.
- Local search and server search.
- Keyboard shortcuts, notifications, tray icon.

**Success criterion:** the user gets by with this client for 1 week without opening Gmail web.

**Non-goals:**
- Full parity with Gmail.
- Calendar and contacts.
- A mobile app.
- Other mail providers.
- A Google-verified app for public distribution.

**Counts as failure even if it technically works:**
- A message silently missed or arriving late.
- A sent message getting lost or going out twice.
- An attachment that cannot be opened or looks broken.
- The UI stalling because it waits for the network.
- A message's content being able to reach the app or the system.
- Tracking pixels loading without permission.

### 1.3 Approaches considered

| | Approach | Pro | Con | Decision |
|---|---|---|---|---|
| **A** | Tauri v2 + Rust core + IMAP (All Mail) + SQLite | Fast first sync, no quota, instant notification via IDLE, no server needed | Gmail IMAP quirks are handled by hand | **Chosen.** The most direct answer to the latency and missed-mail concerns |
| B | Tauri + Gmail REST API | Labels, threads and history built in | Per-user quota: about 100 full messages a minute, so the first sync of 50 thousand messages takes hours. Instant notification needs a server or polling | Rejected. Can replace the sync layer later (§14) |
| C | Native Rust UI (Slint or iced) + separate webview | Pure Rust, low memory | Showing HTML and rich-text composing still need a webview. Two UI technologies to maintain together | Rejected |

### 1.4 Left to the developer

- The choice between Svelte 5 and SolidJS (I suggest Svelte 5, it has the wider ecosystem).
- Visual design details (to be settled with an HTML mockup).
- Sync settings based on the §10 spike results (window size, scan intervals).

## 2. Architecture

```
┌──────────────────────── Tauri app (single process) ──────────────────────────┐
│  Frontend (Svelte 5 or SolidJS + TanStack Virtual + TipTap v3)               │
│     │ commands (JSON)         ▲ events (debounced)       ▲ mail://localhost/  │
│  ───┼─────────────────────────┼──────────────────────────┼──────────────────  │
│  apps/desktop: Tauri commands, mail:// scheme handler, tray, notifications    │
│     │                         │                          │                    │
│  crates/core  ── MailService (the only public API) ──────────────────────────  │
│     ├─ store    (SQLite WAL + FTS5 + migrations)                             │
│     ├─ blobs    (content-addressed file store: raw messages, attachments)    │
│     ├─ sync     (IDLE loop, incremental sync, reconciliation)                │
│     ├─ ops      (persistent action queue: labels, flags, moves, sends)       │
│     ├─ gmail    (async-imap session, X-GM-* mapping, lettre SMTP)            │
│     ├─ auth     (OAuth loopback + PKCE, Keychain)                            │
│     ├─ mime     (mail-parser for reading, mail-builder for writing)          │
│     ├─ render   (ammonia sanitising, cid rewriting, quote detection)         │
│     └─ events   (tokio broadcast: CoreEvent)                                 │
└──────────────────────────────────────────────────────────────────────────────┘
Later: apps/mcp (separate binary, same core, opens SQLite read-only)
```

Decisions and reasons:

- **`core` does not know about Tauri.** It is a plain Rust library. It is easy to test, and the MCP binary uses the same crate.
- **Single process.** No separate daemon. When MCP arrives, it opens SQLite read-only in WAL mode as its own process. WAL allows concurrent reads. No daemon or IPC complexity is needed.
- **No provider abstraction.** `gmail` is a clearly bounded module, not a trait. When a second provider arrives, the trait is extracted from this module. An interface with one implementation would only be a burden today.
- **`account_id` is in every table from the start.** Multiple accounts become a UI feature, not a data change.

## 3. Gmail access

### 3.1 Authentication

- The OAuth 2.0 "installed app" flow is used: loopback redirect (`http://127.0.0.1:<port>`) and PKCE S256. Google recommends this for desktop, the OOB flow is shut down. [V]
- **Bring your own client ID:** the user creates their own GCP project and puts the consent screen in "In production" (unverified) mode. Under Google's rules, single-user personal use needs no verification. "Testing" mode is not used because it expires the refresh token after 7 days. [V]
- Scope: `https://mail.google.com/` (the only option for IMAP/SMTP, restricted).
- The refresh token is kept in the macOS Keychain (`keyring` 4.x). The access token stays in memory only and is renewed before it expires. On `invalid_grant`, the `AuthRequired` event fires and the UI asks for a new sign-in. [V]
- The refresh token dies if it goes unused for 6 months, the password changes, or the limit of 100 tokens per client is exceeded. The app must be able to recover from this. [V]
- Fallback: `AUTH=PLAIN` with an app password. The setup guide describes it as the "quick start".
- The README includes a GCP setup guide. In an open-source distribution everyone creates their own client.

### 3.2 IMAP facts

- **Pre-auth CAPABILITY** (live test): `IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 XYZZY SASL-IR AUTH=XOAUTH2 ...`. [V]
- **After sign-in**, CONDSTORE, MOVE, UIDPLUS, COMPRESS=DEFLATE, SPECIAL-USE and ESEARCH are expected. No QRESYNC. [T]
  - Rule: capabilities are read after sign-in and written to `accounts.capabilities`. The code checks each capability before using it.
- Folder names are localised. Folders are found by the special-use flags in the `LIST` result: `\All \Trash \Junk \Sent \Drafts`. Names are never hard-coded. [V]
- Only `\All` (All Mail) is fully synced. Spam and Trash are not in All Mail. They are synced separately, headers only.
- Identifiers map as follows:
  - `X-GM-MSGID` (u64): the permanent identifier.
  - `X-GM-THRID`: the thread.
  - `X-GM-LABELS`: labels. Both system flags such as `\Inbox` and modified-UTF-7 encoded user labels arrive. [V]
- **async-imap 0.12** provides `select_condstore`, `uid_fetch` with a raw query (including `CHANGEDSINCE`), `uid_store`, `uid_mv`, `uid_expunge`, `idle`, `compress` and a custom `Authenticator`. [V]
  - Gap 1: no `gmail_thr_id()` on `Fetch`. Read the raw `AttributeValue` or send a small upstream patch.
  - Gap 2: no typed API for ESEARCH.
- A message sent over SMTP is saved to Sent by Gmail automatically. No APPEND to the Sent folder. [V]
- **Deleting:** the IMAP settings in Gmail web are not relied on. Messages are moved to the `\Trash` folder with `UID MOVE`. [T: EXPUNGE behaviour in All Mail]
- **Archiving:** `UID STORE <uid> -X-GM-LABELS (\Inbox)`.
- **Connection budget:** at most 3 connections: 1 IDLE, 1 worker, 1 attachment download. Gmail's limit is about 15.
- **Bandwidth:** there is a download limit of about 2.5 GB a day. On `[THROTTLED]` or `BYE`, back off.

## 4. Data model (SQLite, WAL)

```sql
accounts(id, email, auth_kind, capabilities, created_at)
folders(id, account_id, path, special_use, uidvalidity, uidnext, highestmodseq,
        synced_min_uid, last_full_reconcile_at)
messages(id, account_id, gm_msgid UNIQUE, gm_thrid, folder_id, uid,
         internal_date, size, flags, modseq,
         message_id_hdr, in_reply_to, references_hdr,
         subject, from_addr, to_json, cc_json, snippet,
         has_attachments, body_state,          -- none | fetching | ready | failed
         raw_blob)                              -- blob hash of the raw RFC822
labels(id, account_id, name, system_kind, color)
message_labels(message_id, label_id)            -- many-to-many
threads(id = gm_thrid, account_id, last_date, subject, participants,
        unread_count, message_count, label_mask) -- ready-made summary for the list
parts(message_id, idx, mime, filename, size, content_id, disposition, blob)
blobs(hash, size, refcount)                     -- files: blobs/ab/cd/<sha256>; cached remote images: remote/ab/cd/<sha256>
ops(id, account_id, kind, payload, state, attempts, next_attempt_at,
    last_error, created_at)                     -- persistent action queue
drafts(id, account_id, gm_msgid NULL, in_reply_to, html, to_json, ...,
       updated_at, rev, synced_rev, ...)        -- synced with Gmail, see f3b-gmail-drafts.md
draft_trash(id, account_id, gm_msgid, message_id, ...) -- Gmail copies of drafts to remove
messages_fts (FTS5, external content: subject, from, to, body_text)
remote_content_allow(account_id, sender_or_domain)
schema_migrations
```

Decisions:

- **The `threads` table is a cache.** The source is `messages`. It is updated in the same transaction when a message changes. The list query uses keyset pagination with `ORDER BY last_date DESC` and reads a single table. It stays fast even with 100 thousand messages.
- **The raw message is authoritative.** When a body is wanted, the raw RFC822 is downloaded with `BODY.PEEK[]`. It is written to the blob store compressed with zstd, parsed with `mail-parser`, then `parts` and FTS are filled.
  - Why: problems such as charsets, nested `message/rfc822`, broken MIME and TNEF are solved in one place, by a mature parser. This is the basis of the "show incoming mail without trouble" requirement.
  - Cost: opening a message with a large attachment downloads the whole attachment too. The prefetch policy manages this (§5.3).
- **FTS:** the `unicode61 remove_diacritics 2` tokenizer is used. SQLite does not case-convert Turkish `İ/ı` correctly. So Turkish-aware lowercasing is done in Rust before indexing and on the query. [T]
- **Migrations:** forward-only in every release. They run automatically at app start. A backup of the database is taken first.

## 5. Sync engine

### 5.1 First sync

1. Sign in, read CAPABILITY and `LIST`, map the special-use folders.
2. Run `SELECT "[Gmail]/All Mail" (CONDSTORE)`. UIDVALIDITY, UIDNEXT and HIGHESTMODSEQ are recorded **before** fetching.
3. Headers are fetched newest to oldest, in UID windows: `UID FLAGS INTERNALDATE RFC822.SIZE X-GM-MSGID X-GM-THRID X-GM-LABELS BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (...)]`.
   - Each window is one transaction. The `synced_min_uid` cursor is persisted. If the app quits, it resumes where it stopped.
   - The first window (about 500 messages) arrives within a few seconds. The inbox is usable right away.
4. COMPRESS=DEFLATE is enabled if present. Window size is set by a byte budget, not by message count.

### 5.2 Incremental sync (the core of not missing mail)

There are three independent safeguards:

| Layer | Trigger | What it catches |
|---|---|---|
| IDLE | `EXISTS` / `EXPUNGE` / `FETCH` notification | New mail, instantly (within seconds) |
| Short scan | IDLE wake-up + every 2 min | New UIDs via UIDNEXT; flag and label changes via `CHANGEDSINCE`; deletions via `UID SEARCH ALL` if the message count differs |
| Deep reconciliation | Once a day, at launch and on wake from sleep | Full UID and flag comparison; everything CHANGEDSINCE missed |

- IDLE is reissued about every 9 minutes (the server drops it before 29 minutes). TCP keepalive is enabled. On macOS wake-from-sleep and network change events, the connection is re-established and a short scan runs immediately.
- Does a label change bump MODSEQ? [T] If not, the short scan also reads the labels of the last N UIDs (the Mailspring approach).
- If UIDVALIDITY changes, local data is not deleted. The UID mapping is rebuilt from `X-GM-MSGID`. Bodies and attachments are kept.
- The same loop runs less often for Spam and Trash.
- **Health indicator:** the UI shows the last successful sync time and the connection state. If sync fails for more than 5 minutes, a visible warning appears. No silent failure.

### 5.3 Body and attachment download policy

- **All bodies are downloaded locally.** The target account is a few GB. Compressed with zstd it takes less space. Every message then opens offline and everything is searchable locally.
- Downloads go newest to oldest, throttled in the background. Because of Gmail's IMAP download limit of about 2.5 GB a day, everything finishes in about 2 days. Meanwhile server search covers old mail.
- A message the user opens jumps the download queue.
- Attachments are extracted from the raw message into the blob store. The same file is not stored twice. A downloaded attachment never goes to the network again.
- Later: disk quota and cleanup of old blobs. The raw message can always be downloaded again, so cleanup is not data loss.

## 6. Action queue (a UI without latency)

```
User "archive"      → [one transaction: local state updated + row added to ops]
                    → CoreEvent::ThreadsChanged → UI updates instantly (<50 ms)
                    → worker: ops applied to Gmail in order → success: done
                                                     → temporary error: exponential backoff
                                                     → permanent error: local rollback + notification
```

- Actions are identified by `gm_msgid`. The UID is resolved at execution time. Adding and removing labels is set-based and idempotent.
- **Conflict rule:** a change from the server does not overwrite a pending local action on the same message. Pending actions are applied as an "overlay" on the server state. Once the action finishes, the server state is authoritative.
- Action kinds: `set_flags`, `add_labels`/`remove_labels`, `archive`, `move_to_trash`, `mark_spam`, `send`, `save_draft`, `delete_draft`.
- **Sending** (never lost, never sent twice):
  1. The draft is turned into raw MIME with `mail-builder`. We generate the Message-ID. The raw message is written as a blob and a `send` action is queued.
  2. The undo window (10 s) is implemented as a wait. The send can be cancelled during it.
  3. Sending uses `lettre` over `smtp.gmail.com:465` with XOAUTH2. [V]
  4. If the connection drops after DATA, Sent is checked with `X-GM-RAW "rfc822msgid:<id>"` before retrying. If the message is there, it is not sent again.
  5. The message found in Sent is linked to the local record. [T: does Gmail keep the Message-ID]
- **Drafts:** local autosave every 2 seconds. Sync to Gmail with a 10-second debounce: APPEND the new one, then delete the old one.

## 7. Rendering pipeline

```
raw message ─ mail-parser ─► body choice (html > text) ─► ammonia sanitising
  ─► cid: → mail://localhost/att/<id>/<part>    remote URL → placeholder (unless allowed)
  ─► quote detection (gmail_quote, blockquote[type=cite], Outlook) → collapsed block
  ─► mail://localhost/msg/<id>.html  (response headers: strict CSP, nosniff)
  ─► <iframe sandbox="" src=...>  (no scripts, null origin)
```

- **The default view is HTML** (sanitised and safe). One key switches to plain text: the `text/plain` part if present, otherwise `html2text` output. A per-sender "always plain text" preference can also be saved.
- **Security layers:**
  1. Allowlist sanitising with `ammonia` on the Rust side: script, form, base, meta refresh and event attributes are removed.
  2. Document CSP: `default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'`.
  3. The iframe is opened with `sandbox=""`.
  4. Tauri capabilities give the `mail:` origin no IPC permission.
  - [T] A test message must prove that access to `window.parent.__TAURI_INTERNALS__` fails.
- **Tracking pixels and remote images** are blocked by default. They can be allowed per message or per sender. Once allowed, images are fetched through Rust: no cookies or referrer are sent, and the result is cached.
- **Links** do not navigate inside the iframe. Schemes other than `http`, `https` and `mailto` are blocked. A link opens in the system browser (`tauri-plugin-opener`). A warning is shown if the visible text and the real address differ.
- **Attachments** are served from `mail://localhost/att/<id>/<idx>`.
  - Attachments over 8 MB are served only as `Range` slices (4 MB max). In S7, a single 200 MB response took about 2× (400 MB) in memory.
  - Large non-media files are written to a temp file and opened in Quick Look.
  - Images are previewed inline. Thumbnails are made with the `image` crate, macOS ImageIO is used for HEIC.
  - PDF opens in WKWebView's native PDF viewer.
  - Other types get Quick Look or "open with the default app".
  - An attachment saved to disk gets the `com.apple.quarantine` attribute. Executable files raise a warning.
- **Dark mode:** a message with its own background is shown on a white card. Messages without one follow the theme. `filter: invert` is not used.
- **Iframe height (verified in S6):**
  - The iframe is opened with `sandbox="allow-scripts"`, without `allow-same-origin`.
  - The CSP allows only the hash of one fixed script (`script-src 'sha256-…'`). That script reports the height, clicked links and the visible text (for a summary, F6) to the parent with `postMessage`.
  - All scripts in the mail are removed by ammonia anyway.

## 8. Composing pipeline

- **Editor:** TipTap v3 (MIT core), with bold, italic, list, link, quote and image support. Pasted content is cleaned by the ProseMirror schema, Word's `mso-*` leftovers are dropped.
- **Inline images:** a pasted image becomes a `cid:` attachment; a dropped image file stays an ordinary attachment. Bytes go to Rust as binary data, not JSON.
- **MIME generation:** `mail-builder` is used. HTML and the plain text produced by `html2text` go into `multipart/alternative`, inline images into `related`, attachments into `mixed`. [T: the generated MIME tree must be verified by a test]
- **Reply and forward:** a quote header, `In-Reply-To` and `References` are added. Forwarding takes the original attachments from the blob store.
- Gmail has a 25 MB send limit. A warning appears before sending if it is exceeded.

## 9. Events and the frontend contract

- Core event types: `CoreEvent::{ThreadsChanged{ids}, MessageChanged{id}, SyncStatus{..}, AuthRequired, OpFailed{op, error}, NewMail{ids}}`.
- Tauri events are forwarded with a 50 ms debounce. The frontend re-requests only the data in the visible window. 100 thousand rows are never moved into JS.
- Commands: `list_threads(label, cursor, limit)`, `get_thread(id)`, `apply(op)`, `search(q, cursor)`, `compose_*`, `sync_status()`.
- Progress reporting (first sync, large attachment download) uses `tauri::ipc::Channel`. [V]
- Search is two-stage: local FTS first (instant). If results are insufficient or the user asks, a server search with `X-GM-RAW` runs and the results are merged.

## 10. Unknowns and verification spikes (Phase 0)

| # | Question | How to verify | If the answer changes the design |
|---|---|---|---|
| S1 | CAPABILITY after sign-in | Sign in with a real account and record the output | Without CONDSTORE, sync is UID and scan based only |
| S2 | Does a label change bump MODSEQ | STORE +X-GM-LABELS, then CHANGEDSINCE | If not, label reading is added to the short scan |
| S3 | What does EXPUNGE do in All Mail | Try with a test message | Delete and permanent delete semantics |
| S4 | Is the Message-ID kept after SMTP | Send and search Sent | Send correlation strategy |
| S5 | Is the sandboxed iframe unable to reach Tauri IPC | Hostile test HTML | Security model |
| S6 | Iframe auto-height | Prototype | Message view layout |
| S7 | Memory with a large attachment in the scheme handler | 200 MB attachment | Mandatory Range, streaming alternative |
| S8 | Access to `X-GM-THRID` with async-imap | Code reading and a test | Upstream patch or fork |

## 11. Testing and observability

- **Unit tests:** MIME parsing and generation, sanitising (XSS corpus), quote detection, Turkish lowercasing, op queue state machine.
- **Sync tests:**
  - Sync logic is separated from the network. Deterministic tests are written with recorded IMAP session transcripts: disconnect, UIDVALIDITY change, deleted message, conflicting action.
  - Dovecot or GreenMail in Docker is used for general IMAP behaviour. They do not imitate Gmail extensions, so the X-GM path is covered by transcript tests.
- **Real Gmail smoke test:** run by hand or nightly with a separate test account.
- **Mail corpus:** hard real-world messages (Outlook, Apple Mail, newsletters, Turkish charsets, TNEF, nested attachments) are collected. Screenshot regression tests are run.
- **Logging:** written to a file with `tracing`. The UI has a "Diagnostics" screen: sync history, pending and failed actions. No personal data is logged (no subjects or bodies).

## 12. Performance targets

| Measure | Target |
|---|---|
| Inbox visible on cold start | < 1 s (from local data) |
| Opening a cached message | < 100 ms |
| Actions such as archive or star reflected in the UI | < 50 ms |
| New mail visible after arrival | < 10 s |
| Local search (100 thousand messages) | < 200 ms |

## 13. Extension points (built today, used later)

- **MCP:** a separate `apps/mcp` binary. It uses the same `core` crate and opens SQLite read-only. Its tools: search, thread reading, attachment list. No write actions in the first version.
- **Local LLM:** the `core::ai` module connects to an OpenAI-compatible endpoint (Ollama or LM Studio). It does summarising, classification and draft suggestions. Results are kept in a separate table. Mail content never leaves the machine.
  - The LLM always runs in the background. The UI never waits for it.
  - Models (F6 evaluation, 2026-12-17). Measurement: 45 masked real messages (15 TR, 15 NO, 15 EN). Gold facts were written before the summaries. Scoring was blind and in shuffled order.
    - **Summary, default:** `gemma4:e4b-it-q4_K_M`, thinking off, at most 3 sentences, names the sender.
      - Coverage 0.94 (95% CI 0.89–0.97), 1 error in 45 summaries.
      - ~3.5 s per summary, ~3.9 GB memory while running, 6.6 GB file.
    - **Summary, fallback:** `gemma4:e2b-it-q4_K_M`, at most 2 sentences. A setting for low RAM or battery mode.
      - Coverage 0.83 (CI 0.78–0.88), 3 errors.
      - 1.3–1.6 s per summary, ~2.3 GB memory.
    - The model alone makes no difference: e4b with 2 sentences scored 0.84, e2b with 3 sentences 0.86. The gain comes from the two together.
    - The language is detected in code and named in the prompt. Saying "write in the same language" gave English summaries for ~60% of NO messages.
    - Regex HTML cleaning lowered quality. Cleaning is done in Rust based on the HTML structure.
    - **Classification and search:** `embeddinggemma-2:270m-q8_0-text`, the first 1000 characters of the body.
      - 10 multilingual candidates and TR/NO-specific models tied or lost.
      - Category = kNN vote + past label distribution of the same sender address (weight 1). In a backtest, accuracy rose from 85.0% to 88.0%.
      - Domain, thread and contact signals added nothing. No LLM classification.
  - Summaries are made only for newly arrived and opened messages. Summarising 45 thousand old messages with e4b would take ~44 hours.
  - **The model is not kept in memory permanently.** Ollama gets a short `keep_alive` (for example `"30s"`). Work is batched and the model is unloaded when done.
    - Why: during the benchmark free RAM fell to 0.8 GB and swap rose to 2 GB. Memory pressure is real.
  - Large batch jobs (such as the first classification) run while the machine is idle or charging. The exact policy is set in F6.
  - Ollama is the provider. The provider is just a URL.
    - llama-server was slower (1.53 s per summary, Ollama 1.30 s). LM Studio uses the same engines and adds nothing.
    - Ollama's default server settings turned out fastest. Flash attention, KV q8 and ctx 4096 slowed it down.
- **Multiple accounts:** the schema is ready. A sync task per account and a unified inbox query are added. Changed on 2026-12-25: each account gets its own database, see [the F7 plan](f7-accounts.md).
- **Second provider:** a trait is extracted from the `gmail` module and a generic IMAP implementation is written.

## 14. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Google changes its IMAP or OAuth policy | High | Both OAuth and app password are supported. The sync layer can later be replaced with the Gmail API, because ops and store are provider independent |
| HTML mail edge cases | Medium | Corpus and visual regression tests. The plain-text escape hatch is always available |
| IDLE dropping silently | High (mail missed) | Three-layer safeguard (§5.2) and health indicator |
| Gmail tabs (Primary/Promotions) do not appear as labels over IMAP | Medium | If needed, queried with `X-GM-RAW "category:primary"` (see open question) |
| Solo development load | Medium | Phased roadmap. Every phase delivers a product usable on its own |

## 15. Open questions (for the user)

1. ~~Gmail tabs~~. **Decision:** the user uses Primary, Promotions and Spam. All mail is synced, nothing is filtered out.
   - Gmail tabs do not come through as labels over IMAP. So `UID SEARCH X-GM-RAW "category:promotions"` is run for every new UID group and the result is written locally to the `category` field.
   - The inbox has two tabs: Primary (default) and Promotions. Spam stays in a separate view.
   - Notification default (suggestion): Primary only.
2. ~~Amount of local data~~. **Decision:** since the account is a few GB, all bodies are downloaded locally (§5.3).

### 15.1 Decisions after the developer review (my decisions, open to correction)

- **Categories:**
  - A `category` field is added to the `messages` table. Values: `primary`, `promotions`, `social`, `updates`, `forums`.
  - The Promotions tab shows only the `promotions` category. The Primary tab collects all other categories (`primary`, `updates`, `social`, `forums`); Gmail also shows the mail of a turned-off tab in Primary.
  - On the first sync, categories are filled once for all of All Mail with an `X-GM-RAW "category:X"` search. Deep reconciliation refreshes this once a day, so messages that changed tabs in Gmail are updated too.
  - Changing tabs from the app is not in the MVP.
- **Scope of actions:** archive, delete, labelling and mark as read work at thread level (Gmail behaviour). The op carries all `gm_msgid`s in the thread at that moment. Star is per message.
- **Undo:** after archive, trash and label actions a 5-second "Undo" notification appears. Undo queues the inverse action.
- **Permanent delete:** possible only inside Trash and asks for confirmation. It cannot be undone.
- **Spam and Trash:**
  - The body is downloaded when the message is opened.
  - Remote content always stays blocked in Spam and cannot be allowed.
  - Inverse actions are added: `unmark_spam` (back to Inbox) and `restore_from_trash`.
- **Remote content permission:** the "for this message" permission is kept in memory only and is lost when the app quits. A permanent permission is given at sender or domain level and written to the `remote_content_allow` table.
- **Labels (MVP):** existing labels can be applied and new labels created. Renaming, deleting and recolouring labels come later.
- **Platform:** v1 is macOS only. Tray, Quick Look, quarantine and ImageIO are macOS specific. That code lives in the `platform/macos` module.

## 16. Draft roadmap

| Phase | Content | Exit criterion |
|---|---|---|
| F0 Spikes (~1 week) | OAuth, post-auth CAPABILITY, S1–S8 | The unknowns table is closed |
| F1 Reader | Sync, list, thread, rendering, attachments, search | Usable for reading instead of Gmail web |
| F2 Actions | Op queue, archive, delete, label, star, shortcuts | The inbox can be managed |
| F3 Compose | TipTap, attachments, drafts, send, undo | Mail can be sent |
| F4 Daily use | Notifications, tray, autostart, diagnostics, polish | Gmail web stays closed for 1 week |
| F5 | MCP (read-only) | |
| F6 | Local LLM (summaries and classification) | |
| F7 | Multiple accounts | |
