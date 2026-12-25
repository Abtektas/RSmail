# Working on Roligmail with Claude

Start with [CONTRIBUTING.md](CONTRIBUTING.md) (build, checks, pull requests), the Status section of [README.md](README.md) (tested, not tested, missing, known problems) and the [roadmap](docs/roadmap.md). Next piece of work: [several accounts](docs/f7-accounts.md). Planned for later: [translation and summaries on Linux](docs/f6-local-llm.md#linux-translation-and-summaries).

## Rules

- Everything in the repository is in English: code, comments, UI texts, docs, commits, pull requests.
- The repository is public. No credentials, real mail, real addresses or other personal data in code, tests, logs, commits, pull requests or screenshots. Commit with a GitHub noreply address.
- Security findings go into a private advisory ([SECURITY.md](SECURITY.md)), never into an issue, a pull request or the README while they are open.
- The maintainer decides on every merge, push to `main`, force push, release and deletion (files, branches, worktrees, mail). Ask first.
- Nobody but the user types a password, an app password or a token.
- A test that sends mail or changes a real mailbox needs the maintainer's yes each time. Do not open unread mail to look at something: that marks it as read.
- New work starts on a new branch from a fresh `origin/main`, one topic for each pull request. Say in the pull request what was not tested.
- Change the Status section of the README, with its date, in the pull request that changes what it says.
- Do not start many agents without naming the cost first.

## Traps

- **Schema version 4.** Some databases were opened by an early build whose version 4 is not the one in `main`. The repair in `migrate()` (`crates/core/src/store/migrations.rs`) and its test must stay. When two open branches add a migration, the one merged later takes the next number. An older build cannot open a newer database: copy the data folder before the first start with a new migration.
- **Draft digests** are stored in the database. Changing what `compose::html_to_text` returns would make every synced draft look edited. Text for showing a mail comes from `mail_text`.
- **Text for summaries** comes from the page itself in WebKit (`crates/core/src/render/frame.js`). Finding hidden text by reading CSS in Rust was tried, missed many cases and could crash the app.
- **Speed of lists.** A list with fewer hits than one page makes SQLite ask every conversation. `Starred`, `Spam` and `Trash` therefore collect their threads first (`store/threads.rs`). Time new list queries on a large mailbox.
- **CI.** GitHub is sometimes short of macOS runners. A job that ends after about 15 minutes with no steps is not a fault of the code: run it again.

## Looking at the window

`npm run mock` in `apps/desktop` shows the window with made-up mail in a browser, on any system. New commands of the window need an answer in `preview/main.js`. Look at light and dark, `?density=compact`, and a window about 880 px wide.

To try the built app without the real mailbox, build it with another name and identifier (`--config '{"productName":"RoligmailTest","identifier":"…"}'`) and start the binary with `HOME` set to an empty folder.

## Installing a build on the maintainer's Mac

Only on that Mac, and only when asked.

1. `sh scripts/build-app.sh` on the commit that is merged, or on a branch with the same tree. Check it with `codesign --verify --deep --strict`.
2. In `mail.db`, opened read-only, see that no draft was changed in the last minute and that no send waits in `outbox`. Note the number of mails and the ids and revisions of the drafts.
3. Quit the app with AppleScript, so that it saves open drafts, and wait until the process is gone.
4. Copy the installed app aside with `ditto`, then `rsync -a --delete` the new one over it and check the signature again.
5. Start it. After the first sync, compare the mails and the drafts, run `pragma quick_check`, and look for warnings in `~/Library/Logs/Roligmail/`.

A build signed with an "Apple Development" certificate is for that Mac only. The certificate holds a private address, so such a build is never published.

## Open points that stand nowhere else

- Measure the summaries again with new mails; this was not done before 0.1.0. The text given to the model has changed since the first measurement ([f6-local-llm.md](docs/f6-local-llm.md)).
- A download for others needs a Developer ID certificate and notarisation; the maintainer decides on the Apple Developer account.
