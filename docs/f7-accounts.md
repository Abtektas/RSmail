# F7: more than one account (plan)

Status: planned on 2026-12-25. Steps 1 to 3 are built, steps 2 and 3 not yet tried with a second real account; steps 4 and 5 are not built. Phase F7 of the [roadmap](roadmap.md).

## Goal

Several Gmail accounts in one window: each syncs on its own, the sidebar switches between them, and "All inboxes" shows them together. With one account the app looks and works as it does today.

Not in this phase: providers other than Gmail, moving mail between accounts, a separate colour theme or separate settings files per account.

## Where the code was tied to one account

As it was before step 1.

| Place | Before step 1 |
|---|---|
| `store/mod.rs` `first_account`, `service.rs` `MailService::open` | Opens the first account in the database |
| `service.rs` `account_for`, `take_reported` | Refuse a second address with `OtherAccount` |
| Table `kv` | One value each for the last sync, the way to sign in, the body budget and the path of the Google client file |
| `sync.lock` | One per data folder |
| `src-tauri` `state.rs` `AppState` | One service, one scheduler, one sync problem, one history, one open thread |
| `commands.rs` | `svc(&state)` gives the only service; ids carry no account |
| `scheme.rs` | `mail://localhost/msg/<id>.html` and the routes for attachments and images carry no account |
| `notify.rs` | The id of a mail notification is the thread id alone |
| `apps/mcp`, `apps/mailctl` | Read one data folder (`MAILCLIENT_DATA_DIR`) |

Already ready: every table that needs it has `account_id`, and the Keychain entries carry the address (`refresh_token:<address>`, `app_password:<address>`).

## Decision: one folder and one database per account

```
mailclient/               account 1, stays where it is
  mail.db  blobs/  remote/  sync.lock
  settings.json           for the whole app
  accounts/
    2/  mail.db  blobs/  remote/  sync.lock
    3/  …
```

`MailService` already takes a data folder, so an account is one more `MailService` on its own folder.

| | One folder each (chosen) | One database for all |
|---|---|---|
| Mail that is there now | Not touched, no migration | `kv` must be split by account |
| A fault while the new account syncs | Cannot reach the other mailbox | Same file |
| First full sync of a new account | Writes to its own file | Makes the other account wait for the write lock |
| Removing an account | Delete its folder | Delete rows in about ten tables, and only those blobs that no other account uses |
| All inboxes, search | Merge the sorted lists of the accounts | One query |
| The same attachment in two accounts | Stored twice | Stored once |

This departs from the [design](2026-12-10-gmail-client-design.md), which planned one database. `account_id` stays in the tables; each database holds one account.

Rules:

- Folder names are numbers, not addresses, so paths and logs hold no address.
- A number is not given out again after its account is removed. Otherwise an old notification could open a mail of another account.
- An address can be added once. Compare with `mailbox_key`, as sign-in does now. Adding one that is already here signs in to that account again.
- Removing account `n` first writes `accounts/<n>.removing`. From then on it is no account any more, and a removal that was cut short goes on at the next start. When its files are gone, the marker becomes `accounts/<n>.removed`, which keeps the number from being given out again.

## Ids

The window treats ids as opaque text. An id gets the number of its account in front, for example `2-1885474521709770048`, and is taken apart in one place (`dto.rs`). That covers ids of threads, messages, drafts, outbox entries and undo tokens, and the `mail://` routes. A notification id without a number, from an older version, means account 1.

Commands without an id (lists, search, a new draft, address suggestions, sync now, storage, allowed senders) get the account as an argument.

Two accounts can hold the same `gm_msgid` or draft id, so the bare number must never choose the account.

## Steps

Each step is one pull request that leaves `main` usable.

1. **Several services, no visible change.** `AppState` holds the accounts by number, each with its scheduler, problem, history and lock. Ids and `mail://` routes carry the account. An account that cannot be opened does not keep the others from opening.
   - Done when: with one account nothing changes. Tests with two fake accounts that hold the same ids show that every command and every route reaches the right one.
2. **Add, switch, remove.** "Add account" in Settings and in the sidebar, with both ways to sign in. The sidebar shows the accounts only when there is more than one. Removing asks first, says that the mail stays in Gmail, names drafts and sends that have not reached Gmail, stops the sync, and then deletes the Keychain entry and the folder. For account 1 only its own files are deleted, never `settings.json` or `accounts/`.
   - Until step 5, MCP and `mailctl` know account 1 only. After it is removed, they find no mail, also if another account is there.
   - Done when: a second real account syncs beside the first, both survive a restart, and removing one leaves the other unchanged.
3. **Daily use with two accounts.** The account in a notification, one unread count in the menu bar for all, "From" in the composer, and storage, allowed senders, diagnostics and "Sign in again" per account. A reply always starts from the account that got the mail.
   - "From" can be changed in a new mail only. A saved draft then moves: it is written to the other account with its files, and after that deleted in the first, where its Gmail copy goes to Trash. If the deletion fails, the new copy is removed again, so that the mail is not in two accounts.
   - Done when: a notification of either account opens the right mail, and a reply leaves from the right address.
4. **All inboxes, and search in all accounts.** Pages are merged by date with one cursor per account. Rows show their account. Local hits are merged; ranks of two databases are not comparable, so the order across accounts needs a decision when this step starts. Gmail's own search runs per account, and one that fails does not hide the results of the others.
   - Done when: paging through both inboxes shows every conversation once and in order, also with equal dates.
5. **MCP and `mailctl`.** `search_mail` covers all accounts and names the account of each hit; `mailctl` gets an option for the account. The ids that MCP returns change, so [f5-mcp.md](f5-mcp.md) changes too.
   - Done when: Claude finds and reads mail of both accounts, and still cannot write.

After step 3 the feature can be used every day. Steps 4 and 5 do not depend on each other.

## Risks

- **An action in the wrong account** (send, delete, spam) is the worst fault here. Step 1 therefore comes first and alone, and its tests use equal ids in both accounts on purpose.
- **Quit** must save the drafts and stop the sync of every account.
- **Disk and network.** A mailbox of about 50,000 mails takes about 2.3 GB, and a new account downloads its own. The body budget counts per account, so two accounts can use twice as much.
- **Connections.** Each account keeps its own connections to Gmail, for sync and for reading on demand.
- **Google sign-in.** While the Google Cloud project is in testing, a second address must be one of its test users. An app password has no such step.
- **Going back to an older version** shows account 1 only. The other folders stay unused on the disk.

## Checks that need the Mac

The core and the window can be tested anywhere the CI runs. These need the developer's Mac:

- the signed build and its installation;
- the Keychain, notifications, the menu bar and quitting;
- a second real Gmail account, from step 2 on.

Tests, commits and pull requests hold no real address, mail or password.
