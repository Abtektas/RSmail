# F0 spike results

The spikes ran on 2026-12-10 against the user's real Gmail account, using `spikes/imap_probe`. Mutations touched only a self-sent probe message, matched by its own Message-ID.

## S1: post-auth CAPABILITY

```
IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS
COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED
LIST-STATUS LITERAL- SPECIAL-USE APPENDLIMIT=35651584
```

- CONDSTORE, MOVE, UIDPLUS, COMPRESS=DEFLATE, ESEARCH and SPECIAL-USE are present. QRESYNC is absent. This matches the design.
- Special-use attributes seen: `\All` on `[Gmail]/All Mail`, `\Drafts`, `\Junk` on Spam, `\Trash`, `\Flagged` on Starred, and `\Important`.
- **No folder carries `\Sent`.** The "Sent Mail" folder is hidden from IMAP in this account's Gmail settings. Two user labels from Apple Mail, `Sent` and `Sent Messages`, are present.
  - **Decision:** the Sent view comes only from the `\Sent` label in All Mail's `X-GM-LABELS`. The design already does this. Never require a `\Sent` folder.

## S2: do label changes bump MODSEQ?

**Yes.**
- `UID STORE +X-GM-LABELS` moved MODSEQ from N to N+20.
- `UID FETCH ... (CHANGEDSINCE N)` returned the message.
- STORE also produces unsolicited `FETCH` responses with the new labels and MODSEQ.

**Decision:** CHANGEDSINCE alone catches label changes. Drop the plan's conditional rule `labels_reread_when_modseq_blind`.

## S3: what does EXPUNGE in All Mail do?

**Nothing.** After `UID STORE +FLAGS (\Deleted)` and `UID EXPUNGE`, the message was still in All Mail and was not in Trash.

`UID MOVE <uid> "[Gmail]/Trash"` worked:
- The message left All Mail.
- It appeared in Trash.
- The server returned `COPYUID <uidvalidity> <old-uid> <new-uid>` (UIDPLUS).

**Decision:** delete is always `UID MOVE` to the `\Trash` folder. Never rely on `\Deleted` + EXPUNGE outside Trash. Use COPYUID to learn the new Trash UID without a search.

## S4: does Gmail keep our Message-ID after an SMTP send?

**Yes.**
- A message sent through `smtp.gmail.com` with lettre XOAUTH2 and our own `Message-ID` was found by `UID SEARCH X-GM-RAW "rfc822msgid:<id>"` within 8 s.
- It had labels `\Inbox` and `\Sent` (sent to self).
- `X-GM-THRID` equals `X-GM-MSGID` for a new thread.

**Decision:** the send-correlation and no-double-send check in spec §6 works as designed.

## S8: reading X-GM-THRID with async-imap 0.12

- `Fetch` has `gmail_labels()` and `gmail_msg_id()` but no `gmail_thr_id()`. Its `response` field is private.
- imap-proto 0.17 does parse `AttributeValue::GmailThrId(u64)`.
- `Session::run_command` + `read_response()` gives `ResponseData::parsed()` with every attribute, including `GmailThrId`, `ModSeq` and `GmailLabels`.

**Decision:** `GmailSession` sends its FETCH commands through `run_command` and reads `ResponseData` directly. It does not use the typed `uid_fetch` stream. This also gives it the unsolicited FETCH responses. Optionally upstream a `gmail_thr_id()` accessor later.

**Extra finding (labels):** system labels arrive as `"\\\\Inbox"` in the parsed value. imap-proto does not unescape quoted strings. `labels.rs` must unescape `\\` to `\` before mapping. Add test `unescapes_quoted_system_labels`.

## Other notes

- Rustls panics when both `ring` (from lettre) and `aws-lc-rs` (the tokio-rustls default) are enabled. Install one provider explicitly at startup, or align the features so only one is compiled.
- The probe left the user label `imap-probe` in Gmail (empty). The user may delete it.

## S5: can a mail frame reach Tauri IPC or the network?

**No.** The test rendered hostile HTML from `mail://localhost/msg/*`, served with the CSP `default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'`. The HTML tried:
- `parent.__TAURI_INTERNALS__.invoke('ping')`
- the frame's own `window.__TAURI_INTERNALS__`
- an `onerror` handler
- a `fetch` to `ipc.localhost`
- a remote `<img>` and a CSS `background:url()` pointing at a local canary HTTP server

Results:
- With `sandbox=""` and with `sandbox="allow-scripts"`, the `ping` command was never reached.
- The canary server got zero hits.

**Decision:** the design's layers (ammonia + document CSP + sandbox + no IPC capability for `mail:`) hold, even when scripts are allowed in the frame.

## S6: auto-height of the mail frame

- `sandbox="allow-same-origin"` without scripts **fails**. The parent (`tauri://localhost`) and the frame (`mail://localhost`) are different origins, so `contentDocument` is `null`.
- What works: the frame has `sandbox="allow-scripts"` (no `allow-same-origin`, so the origin is null). The document CSP adds `script-src 'sha256-<hash>'` for one fixed script:

  ```js
  parent.postMessage({h:document.documentElement.scrollHeight},'*')
  ```

  The parent received `{"h":2345}` from origin `null`.
- A rogue inline script in the same document was blocked by the CSP. It sent no message and made no IPC call.

**Decision:**
- Ammonia still strips all mail scripts.
- The renderer appends only the pinned height script, and the CSP allows only its hash.
- The parent accepts `message` events only from that frame's `contentWindow` and only `{h: number}`.
- Re-post the height on load and on image load events, all in the same pinned script.

## S7: big attachment through the scheme handler

- A 200 MB body: `fetch` streamed it in 81 ms. No `Range` header was sent.
- The app process max RSS went from 111 MB to 512 MB. The handler `Vec` plus a copy inside Tauri/WebKit means about 2× the body size is resident.

**Decision:** never serve a large body whole through `mail://`.
- Attachments larger than 8 MB are served only as `Range` slices (`206`, max 4 MB per response).
- For preview of non-media types, write the file to a temp file and open it with Quick Look or the default app.
- Small inline images (< 8 MB) may be served whole.

## S9: how does Gmail treat drafts? (F3b, 2026-12-22)

Run with `crates/core/tests/live_drafts.rs` and Gmail web, on drafts made for the test. No mail was sent.

**Appending a draft** to `\Drafts` with the flags `\Draft \Seen`:
- Gmail keeps our Message-ID and the content, including Bcc, HTML comments and `cid:` images.
- `UID SEARCH HEADER Message-ID` found the draft within 0.5 to 1.8 s after the APPEND. `rfc822msgid:` took about 0.2 to 0.6 s longer.
- The draft is in Drafts and in All Mail with the same `X-GM-MSGID`. All Mail shows the label `\Draft` but not the flag; Drafts shows the flag but not the label.
- A reply draft with In-Reply-To and References joined the thread of its parent.
- A second revision of a draft that is not a reply gets a new `X-GM-THRID`.

**Removing the old revision** with `UID MOVE` from All Mail to Trash also removed it from Drafts. COPYUID was sent. In Trash it keeps the `\Draft` label.

**Gmail web** saves a draft as a new message:
- `X-GM-MSGID`, UID and Message-ID change. `X-GM-THRID`, In-Reply-To and References stay.
- The replaced revision is gone at once and is not in Trash.
- **Opening is enough.** Opening our HTML draft without typing saved a new revision. The plain-text reply draft was only checked after typing.
- The HTML is wrapped in `<div dir="ltr">`, comments are removed, `tbody` is added, and images get a `data-surl` attribute. The class `gmail_quote` on a `blockquote`, the inline styles and Bcc stay.
- The inline image keeps its Content-ID, but its disposition changes from `inline` to `attachment`.
- Gmail may add `\Important` to the draft.

**Not answered:**
- Edits in the Gmail phone app. The user edited both drafts and the phone showed the new text, but for the whole test neither IMAP nor Gmail web had it. Whether a phone edit keeps the thread ID is open.
- Sending a draft from the phone, and purging one revision from Trash. Both were left out on purpose.

**Decision:** link a local draft by `X-GM-MSGID`, find its successor by `X-GM-THRID`, and compare content, not IDs, to decide whether a draft really changed.
