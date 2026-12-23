# F3b: Gmail drafts and inline images

Date: 2026-12-22. Status: implemented except for purging, which waits for T6. Checked against Gmail except for the phone, sending from the phone and purging (section 9). Section 12 lists where the code differs from the first design; the text below describes the code. Builds on F3a (compose, local drafts, outbox).

Goal: Roligmail drafts and Gmail Drafts show the same mail, and an image can be pasted into the text.
Exit criterion: a draft started on the phone can be edited in Roligmail.

`[T]` marks an assumption about Gmail that has not been confirmed yet. What was confirmed is in `spike-results.md`, S9.

## 1. Decisions

Chosen by the user on 2026-12-22:

| # | Question | Decision |
|---|---|---|
| D1 | The draft changed in Gmail and in Roligmail | Keep both, as two drafts. No text is lost; the user deletes one. |
| D2 | When to upload | 10 s after the last edit, and when the panel closes. A draft over 5 MB uploads only when the panel closes. |
| D3 | The draft was sent, deleted or changed on the phone after Send was pressed in Roligmail | Stop the send, tell the user and give the draft back. |
| D4 | A draft is discarded in Roligmail | Its Gmail copy moves to Trash, where Gmail keeps it for 30 days. |
| D5 | Gmail HTML the editor cannot represent | Show a notice. Opening changes nothing; the first body edit simplifies the formatting. The quoted original is kept as it is. |
| D6 | Large pasted images | Sent as pasted, without resizing. |
| D7 | An image file dropped on the window | Stays an attachment. Only a pasted image goes into the text. This replaces "pasted or dragged" in section 8 of the main design. |

Technical decisions that follow:

- **Gmail's copy is replaced, never edited.** IMAP cannot change a message. The new revision is appended first and the old one removed second, so a crash leaves two copies, never none.
- **A new revision is not always a new content.** Gmail web saves a draft again when it is only opened: new `X-GM-MSGID`, new Message-ID, rewritten HTML, same text. Roligmail therefore compares a content digest (4.3). Without it, looking at a draft in Gmail web would create a conflict copy (D1) or stop a send (D3).
- **Old revisions go to Trash and stay there**, so every upload that replaces one leaves a copy there for 30 days. Purging Roligmail's own revisions is not built. It needs T6 to confirm first that it removes only the one message. A revision written by Gmail must never be purged: the formatting D5 simplifies can then be recovered.
- **A draft revision never shares a Message-ID with a sent mail.** `outbox::in_gmail` searches All Mail by Message-ID, and All Mail contains drafts. A shared ID would make a retry take the draft for the sent mail: the mail would be marked sent and lost. Every upload and every send therefore generates its own ID.
- **Existing local drafts upload too**, on the first run after the upgrade.
- **Draft sync does not use the `ops` table.** That queue acts on messages that already have a `gm_msgid`, and reverts them on failure. A draft needs only its latest content sent, so the draft row holds its own sync state.

## 2. Before F3b

- `drafts` holds local drafts. Its `gm_msgid` and `server_state` columns are never written.
- Gmail's drafts already arrive through All Mail with the `\Draft` label, as ordinary messages. They are not in the Drafts view and cannot be edited.
- `mime::build` needs a recipient and leaves out Bcc. Both are right for sending and wrong for a draft.
- `mime::build` already puts attachments with a `content_id` into `multipart/related`.
- `async-imap`'s `append` drops the `APPENDUID` response, so the new message must be found by its Message-ID.
- EXPUNGE does nothing in All Mail (spike S3). Removing a message means `UID MOVE` to Trash; purging means expunging it there.

## 3. Schema: migration 8

Additive, with defaults. It is the next free number after `V7`; check that again before merging.

```sql
ALTER TABLE drafts ADD COLUMN rev INTEGER NOT NULL DEFAULT 1;
ALTER TABLE drafts ADD COLUMN synced_rev INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN from_addr TEXT;
ALTER TABLE drafts ADD COLUMN gm_thrid INTEGER;
ALTER TABLE drafts ADD COLUMN remote_digest TEXT;
ALTER TABLE drafts ADD COLUMN upload_mid TEXT;
ALTER TABLE drafts ADD COLUMN upload_rev INTEGER;
ALTER TABLE drafts ADD COLUMN sync_after INTEGER;
ALTER TABLE drafts ADD COLUMN sync_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE drafts ADD COLUMN sync_error TEXT;
CREATE UNIQUE INDEX drafts_remote ON drafts(account_id, gm_msgid)
    WHERE gm_msgid IS NOT NULL;

CREATE TABLE draft_trash (
    id              INTEGER PRIMARY KEY,
    account_id      INTEGER NOT NULL REFERENCES accounts(id),
    gm_msgid        INTEGER,
    message_id      TEXT,
    gm_thrid        INTEGER,
    digest          TEXT,
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, gm_msgid),
    UNIQUE (account_id, message_id),
    CHECK (gm_msgid IS NOT NULL OR message_id IS NOT NULL)
);
```

| Column | Meaning |
|---|---|
| `rev`, `synced_rev` | Content revision, and the last one Gmail has. The draft is dirty when `rev > synced_rev`. |
| `gm_msgid`, `gm_thrid` | The Gmail revision this row is linked to, and its thread. |
| `from_addr` | Sender, if it is not the account address ("Send mail as" in Gmail). Such a draft is uploaded and sent with it. |
| `remote_digest` | Digest of the content of that revision (4.3). |
| `upload_mid`, `upload_rev` | Message-ID and revision of an upload in progress. Written before the APPEND. |
| `sync_after` | When the next upload is due. NULL: wait for the panel to close. |
| `draft_trash` | Gmail copies still to be removed. It outlives the draft row. `message_id` is for an upload whose `gm_msgid` is not known yet. Thread and digest find a copy that Gmail saved again before it was removed. |

`server_state` stays unused; dropping it gains nothing.

A draft ID is never given out twice, not even after a delete (`kv` key `last_draft_id`). SQLite would reuse the ID of a deleted last row, and an open panel or the outbox may still hold it.

Rollback: `migrate` writes `<path>.bak` first. An older build can open a version 8 database, but edits made with it do not raise `rev`, so they are not uploaded until the draft is edited again in a newer build.

Migration 9 adds one more column, `removed INTEGER NOT NULL DEFAULT 0`: Gmail's copy was sent or deleted there while the draft had newer edits here.

## 4. Data flow

All Gmail work runs in the scheduler's single worker, so an upload and a scheduled send never overlap. `mailctl`'s foreground send uses another connection; the outbox check in 4.2 and the recovery in 4.4 cover it.

Order inside `pass`:

1. Recover interrupted uploads (4.2, step 5).
2. `outbox::send_due`, with the draft check (4.4).
3. `ops::drain`, then `new_mail` and `shallow`, as today.
4. Pull drafts (4.3).
5. Push drafts (4.2).
6. Empty `draft_trash` (4.5).
7. Deep reconcile and bodies, as today.

Pull comes before push, so a change made on the phone is seen before Roligmail overwrites it. The worker's wait also ends at the earliest `sync_after`.

### 4.1 Local save

- `save_draft` takes the `rev` the panel loaded. If it matches the row, the row is updated, `rev` goes up by one and `sync_after` is set to now + 10 s.
- If it does not match, a pull replaced the row meanwhile. The panel's text is stored as a **new, unlinked draft** and the new ID and `rev` are returned (D1). `DraftSession` already takes its ID from the save result.
- A draft whose estimated size is over 5 MB gets `sync_after = NULL`.
- Closing the panel sets `sync_after` to now and wakes the worker.
- At startup every dirty draft gets `sync_after = now`. This covers a crash or a quit with the panel open.
- A save that changes nothing does not raise `rev`.

### 4.2 Push

For each draft that is dirty, due, and without a `scheduled` or `sending` outbox row:

1. Build the draft MIME: recipients optional, `Bcc` header included, new Message-ID.
2. Claim it in one statement: set `upload_mid` and `upload_rev` only if no active outbox row exists and `rev` is still the one that was built.
3. APPEND to the `\Drafts` folder with flags `\Draft \Seen`.
4. Find the message in All Mail by its Message-ID (a plain header search; the whole upload took 1.7 s live) and read `X-GM-MSGID` and `X-GM-THRID`. In one transaction: put the old `gm_msgid` in `draft_trash`, link the new one, set `remote_digest` and `synced_rev = upload_rev`, clear `upload_mid`.
5. Recovery: a row with `upload_mid` set was interrupted. If Gmail has that Message-ID, continue with step 4. If a search repeated for 10 s does not find it, clear it; the draft is still dirty and uploads again. Its Message-ID goes to `draft_trash`, so a copy that shows up in the next 20 minutes is removed and not imported.

If the draft row disappeared during the upload, the appended message goes to `draft_trash`.

`SpecialUse` gets a `Drafts` variant for folder lookup. It is **not** added to `SYNCED`: its messages are already in All Mail.

### 4.3 Pull

Input: the messages in the All Mail folder that have the `\Draft` **label** (in All Mail the `\Draft` flag is not set), minus those named in `draft_trash` or matching an `upload_mid`.

A linked revision that is still there needs nothing. For one that is gone, look for its successor: an unlinked draft in the same `gm_thrid`. Gmail web keeps the thread ID when it saves a draft; for the phone this is [T]. An upload by Roligmail starts a new thread unless the draft is a reply, which does no harm, because Roligmail records the new ID itself. The successor counts only if exactly one linked draft vanished and exactly one unlinked draft appeared in that thread. Anything else is treated as "no successor".

| Gmail | Local clean | Local dirty |
|---|---|---|
| New unlinked draft | Import as a new row | Import as a new row |
| Replaced by a successor with the same digest | Link the new revision, content unchanged | Link the new revision, stay dirty |
| Replaced by a successor with other content | Replace the content, keep the row ID, raise `rev` and `synced_rev` | Import the successor as a new row; unlink the local row, which then uploads as its own draft (D1) |
| Gone, no successor | Delete the row | Unlink, keep it and set `removed`; it uploads as a new draft |

- **Digest:** a hash of the bare From (if it is not the account), To, Cc and Bcc addresses, the subject, the text of the sanitised HTML with whitespace collapsed, and the attachments (blob hash and Content-ID). It is always computed from the raw message through the importer, for Roligmail's uploads too, so both sides go through the same code. A change of formatting alone does not count as other content. For a dirty draft the local version then wins; Gmail's version stays in Trash.
- The local message list only suggests that a draft is gone. Before anything is removed or unlinked, Gmail is asked for that `gm_msgid`.
- At most 20 drafts are downloaded per pass, so new mail does not wait for a long list.
- A draft waiting in the outbox is never changed by a pull, also if Send was pressed while the pull was running. The check in 4.4 handles it.
- A new draft with the thread and digest of a `draft_trash` row whose message is gone was only opened in Gmail web after it was discarded or sent here. It takes the place of that message in `draft_trash`. For this, a row whose message is gone stays for one more pass.
- The importer fetches the raw message itself if the body slice has not reached it. Until the raw message is stored, the row is left alone.
- `CoreEvent::DraftsChanged` tells the UI. An open panel without unsaved edits reloads. One with unsaved edits keeps its text, and its next save takes the `rev` mismatch path.

**Import** turns the raw message into a `Draft`:

- To, Cc, Bcc, Subject, In-Reply-To and References come from the headers. `kind` is `reply` if In-Reply-To is set, otherwise `new`. A replaced row keeps its `kind` and `forward_of`.
- The quote is split off at the Roligmail mark, or at the first `gmail_quote` element. Gmail web removes the comment on every save, so the second case is the normal one. The import keeps `class` and `style`, so the original looks the same when it goes out again. If there is text below the quote, or between its parts, nothing is split off: it may be the user's answer, and it must stay editable.
- For that split to be right, `prefill` puts the whole quoted part, including the "On ... wrote:" line, in one `<div class="gmail_quote">`, for replies and forwards. That Gmail web keeps this `div` is [T]; it kept the class on the `blockquote`.
- The HTML is sanitised with the `clean_with_cids` rules plus the presentation attributes the reader allows. A plain-text draft becomes escaped paragraphs.
- Parts go to the blob store. A part whose Content-ID the HTML shows is an inline image; every other part is an attachment, as in `new_forward`. The disposition must not decide: Gmail web changed our inline image to `attachment`.

### 4.4 Send

`send` builds the mail and queues it for 10 s, as before. It takes the `rev` the panel shows and refuses another one, so nobody sends a version they have not seen; the panel then shows the new version. The Gmail copy stays until the mail is out.

Before SMTP, `send_due` does this in order:

1. For a row attempted before, the existing Message-ID check. If the mail is already in Gmail, it is done.
2. If the draft has an `upload_mid`, finish or clear that upload.
3. If the draft is linked, check that its `gm_msgid` is still in All Mail with the `\Draft` label. If it is gone, look for a successor as in 4.3. One with the same digest is linked and the send goes on: the draft was only opened. Otherwise the row becomes `failed`, `SendFailed` tells the user the draft changed in Gmail, and the draft is unlinked and editable again (D3). Failing the row and unlinking are one transaction: an unlinked draft would pass the check after a crash. The next pull applies the table in 4.3.
4. SMTP.

`finish_send` puts the linked `gm_msgid` in `draft_trash` in the same transaction that deletes the draft and marks the row sent. A crash at any point leaves either a queued send that is checked first, or a sent mail whose draft is still due for removal.

This narrows the double send but cannot rule it out: the phone can still send between step 3 and step 4, or send later from an offline copy. In the live test a phone showed its edit for minutes while the server did not have it, so a late phone is a normal case. IMAP offers no lock against that.

### 4.5 Removing Gmail copies

For each `draft_trash` row:

1. Resolve `message_id` to a `gm_msgid` if needed. Not found: the row is done.
2. Find the message in All Mail by `gm_msgid`, and confirm that it still has the `\Draft` label. A message without the label was sent and must not be touched.
3. `UID MOVE` it to Trash.

Nothing is expunged. Discarding a draft puts its linked copy here (D4), and any `upload_mid` as `message_id`. The confirmation says that the text is deleted here and that a copy in Gmail moves to Trash, which is true in both cases.

## 5. Inline images

- **Paste:** the editor takes image data from the clipboard and sends the bytes to a new command `add_inline_image` as a raw IPC body, not JSON.
- **Checks in Rust:** only PNG, JPEG, GIF and WebP, decided by the file signature and not the declared type. SVG is refused. The size limit is the 25 MB send limit.
- **Storage:** the bytes go to the blob store. The draft gets an `AttachmentRef` with a random `content_id`, and the HTML gets `<img src="cid:...">`.
- **Cache eviction:** cached remote images live in a directory of their own since PR #21, so trimming that cache cannot remove a file a draft uses.
- **Display:** a TipTap image node keeps `cid:` in the document and shows `mail://localhost/draft-cid/<draft id>/<cid>`. The route serves only inline images of that draft. The panel saves the draft before inserting the node, so the route can find it.
- **Dependency:** `@tiptap/extension-image`, same version and licence as the other TipTap packages.
- **Pasted HTML:** only images that belong to this draft are kept. If the clipboard has text as well as an image (Excel, Word), the text is pasted.
- **Remote images in an imported draft** stay in the HTML until the text is edited. The editor does not show them, the notice (D5) appears, and nothing is fetched.
- **Removed images:** the reference stays while the panel is open, so editor undo works. `mime::build` leaves out an inline image the HTML no longer shows, and `encodedSize` does not count it.
- **UI list:** inline images are not listed as attachments.

## 6. UI

- The Drafts view lists local rows, which now include imported ones. A row can show "Not in Gmail yet" or the reason Gmail refused it.
- A `\Draft` message in a thread shows "Draft" and an Edit button that opens the linked row. Reply and Forward act on the last message that is not a draft.
- Switching between Reply, Reply all and Forward saves the old panel first, and the new one goes on from that revision.
- **Simplification notice (D5):** shown if the typed part has something the schema drops: tables, headings, fonts, colours or other styling. Gmail's plain `<div dir="ltr">` and `<br>` must not trigger it. Opening a draft does not mark it dirty, and editing only the subject or recipients keeps the original HTML.
- A panel reloads only if nothing is unsaved, no file is on its way and the cursor is not in an address or subject field. Otherwise it reloads when that is over. It keeps the cursor position and never takes the focus from another field.
- If the draft was sent or deleted in Gmail, an open panel keeps the text and says so. It is saved as a new draft only if the user edits or sends it, and Send asks first, because the mail may have gone out already. The mark is stored with the draft (`removed`, migration 9), so it also holds for a draft with edits Gmail did not have, for one that is opened later, and after a switch between reply, reply all and forward. The core refuses to queue a marked draft until the user has confirmed.
- Discard names the revision on screen. If Gmail's version replaced it, nothing is deleted and the new version is shown.
- Send and close wait for pasted and picked files.
- After a save returned another draft ID, a toast says that both versions were kept.

## 7. Limits

- Send limit: 25 MB encoded, unchanged.
- Upload limit: Gmail's `APPENDLIMIT`, 35,651,584 bytes in the spike. A larger draft stays local and says so. The value is a constant (`MAX_APPEND_BYTES`).

## 8. Failure cases

| Case | Result |
|---|---|
| Offline | Edits stay local and dirty. They upload after the reconnect, after a pull. |
| Crash before or during APPEND | `upload_mid` is set and Gmail does not have it: cleared, uploaded again. |
| Crash after APPEND, before linking | Recovery finds the Message-ID and links it. No second copy. |
| Crash after linking, before the old copy is removed | `draft_trash` still names it. The pull ignores it, so it does not come back as a new draft. |
| APPEND refused (size, quota) | `sync_error` is shown. The next edit or a restart tries again. |
| Connection lost | Reconnect, as for any sync error. The upload goes again after 30 s, 1 min, 5 min, then every 15 min. |
| A file of the draft is missing on disk | `sync_error` is shown. Other drafts and the sync go on. |
| Gmail shows the appended draft only after the 10 s search | It uploads again. The late copy goes to Trash; after more than 20 minutes it would be imported as a second draft. |
| Edit during an upload | `synced_rev` becomes `upload_rev`, which is below `rev`: the draft stays dirty and uploads again. |
| Send pressed during an upload | The upload finishes and is linked. The send check sees the new revision. |
| Discard during an upload | The appended copy is removed through `draft_trash`. |
| Sent on the phone while Roligmail has unsynced edits | The local draft stays as a new draft. It is never sent by itself. |
| Draft only opened in Gmail web | New revision with the same digest: linked, no copy, no stopped send. |
| Phone uploads its edit late, after Roligmail replaced the draft [T] | Whatever Gmail makes of it is a new or changed draft for the pull. Roligmail text is kept; a duplicate is possible. |
| Thread ID not stable, or two drafts in a thread change at once | No successor is matched. The result may be a duplicate or a new row ID, never lost text. |
| Address in the draft that does not parse | Left out of the Gmail copy, kept locally. The upload does not fail. |
| Imported raw message cannot be parsed | Not imported. The message stays visible in All Mail. |

## 9. Test plan

**Live tests (task 1).** Ignored by default, like those in `tests/live.rs`. They use drafts with a fixed test subject, touch no other message and need the user's go-ahead.

Results of 2026-12-22, details in `spike-results.md`, S9:

| Test | Question | Result |
|---|---|---|
| T1 | Does an appended draft keep our Message-ID, and is it found at once? | Yes. |
| T2 | What changes when the draft is edited elsewhere? | Gmail web: new `X-GM-MSGID` and Message-ID, same `X-GM-THRID`, even if the draft is only opened. Phone: **not tested**, its edit never reached the server. |
| T3 | Does a reply draft join its thread? | Yes, and a web edit keeps In-Reply-To and References. |
| T4 | Do Bcc, the quote and `cid:` images survive? | APPEND changes nothing. Gmail web keeps Bcc, `gmail_quote` and the image, and drops the quote comment. Phone: **not tested**. |
| T5 | Does a draft sent on the phone keep its `gm_msgid`? | **Not run**: it sends a mail. The check in 4.4 requires the `\Draft` label, so either answer is safe. |
| T6 | Does expunging in Trash remove one revision and nothing else? | **Not run**: it deletes permanently. Do not enable purging before it passes. |

After the implementation, `probe_6_engine` ran the real upload, replace and discard code against Gmail with a temporary database: each upload was linked after 1.7 s and both revisions ended in Trash. The pull was only tested with `FakeImap`, because it would have read the user's own drafts.

**The design does not depend on the open phone answer.** If the phone keeps the thread ID, it behaves like Gmail web. If it does not, the old draft counts as gone and the edited one as new. A clean local row is then deleted and the edited draft imported; a dirty one is kept next to it. Only the row ID changes, so an open panel loses its link. No text is lost in either case.

**Core tests with `FakeImap`.** It needs a Drafts folder, APPEND, and an "edited on the phone" helper that replaces a message.

- Every cell of the table in 4.3, and every row of the table in section 8.
- Crash points: stop after each step of 4.2, 4.4 and 4.5, run a new pass, and expect one remote copy and no lost text.
- Send: a vanished draft stops SMTP; a present one goes out once; a retry with the draft still in All Mail is not taken for a sent mail.
- Migration: version 8 is added to `every_known_database_reaches_the_same_schema`; old drafts come out dirty.
- MIME: a draft without recipients, with Bcc, with inline images, and with an unused inline image.
- Digest: the recorded Gmail web rewrite of a draft (S9) equals the original; one changed word, address or attachment does not. Opening a draft in Gmail web neither makes a copy nor stops a send.
- Import round trip: `build_draft` then import gives the same draft. Add synthetic Gmail samples to the corpus.

**UI tests.** Paste an image; reopen a draft with an image; opening a draft does not save it; the notice appears for a table and not for plain Gmail markup; a clean panel reloads; a changed ID shows the toast.

**Acceptance, by the user:** start a draft on the phone, edit it in Roligmail, see the edit on the phone, send it from Roligmail. The mail arrives once and the draft is gone from both.

## 10. What is left

1. The phone part of T2 and T4, then T5 and T6, each with the user's go-ahead.
2. Purging Roligmail's own old revisions, only after T6 passed. It needs a column that marks revisions Roligmail appended.
3. The acceptance run in section 9.

## 11. Out of scope

Resizing images, dropping images into the text, editing tables or colours, merging two versions of a draft, scheduled send, and drafts of several accounts (F7).

## 12. Differences from the first design

| First design | Now | Why |
|---|---|---|
| `remote_ours`, `purge`, `trash_uid`, `trash_validity` | Not in the schema | They only serve purging, which is off. A later migration can add them. |
| The appended draft is looked up in Drafts | Looked up in All Mail | The next steps need All Mail anyway, and the message has the same ID in both. |
| The discard confirmation tells local and Gmail drafts apart | One text that is true for both | The panel need not know the sync state. |
| `APPENDLIMIT` read from the capabilities | Constant | It is above the send limit, so it only matters for drafts that could not be sent. |
| An older draft ID could be reused by SQLite | IDs are never reused | A late save from an open panel could have overwritten another draft. |
| The editor adds an empty last line | Turned off | Only opening a draft that ends in a list would have changed it. |
