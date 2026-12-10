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

## S5–S7

These are pending (Task 2, `spikes/tauri_render`).
