# F4: daily use (plan)

Status: built. The exit criterion, a week without Gmail in the browser, is open. The text is the plan as it was; since then a settings screen has come.

Scope: notifications, tray, autostart, diagnostics screen, polish.
Exit criterion ([roadmap](roadmap.md)): Gmail web stays closed for one week.
Design: [main design](2026-12-10-gmail-client-design.md) §2, §5.2, §11, §15.

## Defaults (overrule any of them)

| # | Default | Reason |
|---|---|---|
| 1 | Notify only for unread Inbox mail that the Primary tab shows (everything but Promotions) | Design §15 suggestion; "Primary" means the same thing in the list and in notifications |
| 2 | A notification shows sender and subject, never the body or snippet | Enough to decide whether to open it |
| 3 | More than 3 new messages at once become one "N new messages" notification | Catch-up after sleep must not flood |
| 4 | Notification sound on (system default) | Missing mail counts as failure |
| 5 | Closing the window hides it; Cmd+Q and the tray's Quit end the app | Sync must survive Cmd+W; Quit stays a real quit. It waits up to 3 seconds for the window to save open drafts |
| 6 | The Dock icon stays | A menu bar item can be hidden behind the notch |
| 7 | Tray title and Dock badge show unread Primary threads; nothing at 0 | Same number as the sidebar |
| 8 | "Open at login" is off until the user turns it on; a login start shows no window | An app should not add login items by itself |
| 9 | Settings are three check items in the tray menu: Notifications, Show sender and subject, Open at login | No settings screen for three switches |
| 10 | Logs are kept 7 days in `~/Library/Logs/Roligmail/` | Long enough for the one-week trial |
| 11 | Local builds are signed with one stable identity, not notarised | Nothing is distributed yet |

## Decisions

| Topic | Decision | Reason |
|---|---|---|
| Notification API | `UNUserNotificationCenter` from `platform/macos` (`objc2-user-notifications`), not `tauri-plugin-notification` | See below |
| Click on a notification | The notification carries `gm_thrid`; the delegate is set at launch and opens that thread | Also works when the click launches the app |
| Permission | Ask once, after the first successful sign-in; read the real state afterwards | The prompt has context there; a denied state is shown, not hidden |
| Tray | Tauri's built-in `tray-icon` feature, template icon, `set_title` for the count | Supported on macOS, no plugin |
| Close | `CloseRequested` → `prevent_close` + hide; `RunEvent::Reopen` shows the window | Dock click must bring it back |
| Autostart | `tauri-plugin-autostart`, `MacosLauncher::LaunchAgent`, argument `--hidden` | Official, small; `SMAppService` can replace it later |
| Second instance | `tauri-plugin-single-instance` shows the running window | A login start and a manual open must not make two apps |
| Sync while hidden | Same process, plus an `NSProcessInfo` activity (`userInitiatedAllowingIdleSystemSleep`) | Guards timers against App Nap without keeping the Mac awake |
| Wake from sleep | `NSWorkspaceDidWakeNotification` → `wake_now`, which reconnects both IMAP connections | Today nothing calls `wake_now`, and an IDLE can stay dead for 9 minutes |
| Network change | No monitor in F4 | Errors already reconnect with a backoff of at most 5 minutes |
| Settings storage | `settings.json` in the data directory | No schema migration for three booleans |
| Sync history | The last 100 sync events in memory, plus the log file | No schema migration; history before a restart is in the log |

### Why not the official notification plugin

Checked in the plugin's source (`plugins/notification/src/desktop.rs`, 2.8.1):

- `request_permission` and `permission_state` always answer `Granted` on desktop, so a user who denied or never allowed notifications cannot be told.
- On macOS it goes through `notify-rust`, whose default backend is `NSUserNotificationCenter`, [deprecated by Apple](https://developer.apple.com/documentation/foundation/nsusernotificationcenter). The `UNUserNotificationCenter` backend is a preview feature the plugin does not enable.
- Under `tauri dev` it posts as Terminal.

Since 2.6.0 it does report clicks on desktop. If the spike (task 1) shows that the Apple API cannot work with a local signature, the plugin is the fallback: clicks work, permission state does not.

### Signing

- `UNUserNotificationCenter` needs a bundled, signed app. Outside a `.app` bundle the code must not touch it: notifications are off under `tauri dev`.
- Apple and Tauri do not say whether an ad-hoc signature is enough. An ad-hoc signature also changes with each build, so macOS may treat a rebuild as another app (permission and Keychain prompts).
- Plan: sign with one identity (a free Apple Development certificate, or a self-signed one) through `APPLE_SIGNING_IDENTITY`; [no notarisation](https://v2.tauri.app/distribute/sign/macos/). The spike confirms this.
- The app is run from `/Applications`: the LaunchAgent stores the executable's path.

### A gap that blocks "Primary only"

A new message has no category when `NewMail` is emitted. `messages.category` is filled by the first sync and then only by the daily deep reconcile. Until then a new promotion counts as Primary, in notifications and in today's Primary tab, although design §15 says new UIDs are categorised. Task 2 fixes this first: after fetching new UIDs, search `X-GM-RAW "category:promotions"` (and the others) limited to those UIDs, then publish. If the search fails, `NewMail` is still published and the message counts as Primary.

## Behaviour

### Notifications

- Trigger: `NewMail`, filtered to unread, not from the account's own address, category other than `promotions`.
- Title: sender name (or address). Body: subject, or "(no subject)". With "Show sender and subject" off: title "Roligmail", body "New mail".
- Identifier: `gm_thrid`, so a second message in a thread replaces the first. More than 3 threads at once: one summary; its click opens the Primary tab.
- A thread read or removed elsewhere has its delivered notification withdrawn.
- No notification for a thread that is open in a focused window. The open thread shows the new message by itself, and marks it read only while the window has the focus.
- Also notify, once, for: a send that failed for good; a sign-in that expired. Neither names a recipient or subject.
- Click: show and focus the window, leave search and Drafts, open the thread. An open composer stays as it is. A thread that no longer exists opens the Primary tab.
- A click that launches the app: the target is kept in `AppState` until the frontend asks for it.

### Tray, window, login

- Tray menu: Open Roligmail, the three check items, Diagnostics, Quit Roligmail.
- The count updates on `threads-changed`; the tray shows a warning icon while `sync-status` has a problem or a warning.
- Hidden window: notifications and counts are done in Rust and do not depend on the web view. On becoming visible the frontend refreshes.
- Cmd+Q while a send is in its undo window: the send stays queued and goes out at the next start (current behaviour, unchanged).

### Diagnostics screen

- Opened from the tray and from the sidebar's sync line.
- Shows: connection state, last successful sync, current problem, pending bodies, sync history, pending and failed actions (kind, age, attempts, error), notification permission (with a button to System Settings when denied), app version.
- Buttons: "Sync now" (`wake_now`), "Show log file". No retry or delete of actions in F4.

### Logging

- `tracing` with `tracing-appender`, one file a day (UTC), level `info`; `ROLIGMAIL_LOG` overrides it with another level (`off` to `trace`).
- Kept: today's file and those of the 7 days before.
- Only Roligmail's own lines, at every level: a library may log what it sends and receives.
- Without a writable log directory the lines go to stderr.
- Replaces the `eprintln!` calls in the shell.

## Privacy

- **Locked screen:** macOS decides what a locked screen shows (System Settings → Notifications: show previews, and whether to notify while locked). The app cannot reliably detect the lock and does not try. "Show sender and subject" off is the app-level guarantee. The README says both.
- Notification Center keeps delivered notifications; reading the thread withdraws its own.
- **Logs:** counts, ids, durations, error classes. Never subject, sender, recipient, body, snippet, search text, file name, URL or token. Server and SMTP error texts can contain addresses, so they are logged as a class and status code only. The full text stays on the Diagnostics screen.
- The account address is not logged.

## Failure cases

| Case | Behaviour |
|---|---|
| Permission denied or revoked | No notification; Diagnostics says so; tray count still works |
| Focus / Do Not Disturb | macOS holds the notification; nothing to do |
| Not running from a bundle | Notifications off, one log line |
| Posting fails | Log the error class; sync is not affected |
| Category search fails | `NewMail` still published; counts as Primary |
| App quits between storing a message and notifying | No notification; the tray count shows it |
| App moved after "Open at login" was set | The check item is re-registered at the next launch |
| `settings.json` missing or unreadable | Defaults; the file is rewritten on the next change |
| Log directory not writable | The app runs without a file log |
| Another process holds the sync lock | Existing banner; the tray shows the warning icon |
| Mac wakes without network | Reconnect backoff, at most 5 minutes; health warning after 5 minutes |

## Test plan

Unit and fake-IMAP tests (CI):

- Core: new promotion is categorised before `NewMail`; a failed category search still emits it; `wake_now` reconnects both connections.
- Notification rules as a pure function: unread, own address, promotions, summary threshold, previews off, no subject, focused open thread.
- Settings: missing file, broken file, round trip.
- Log redaction: run a sync and a failing send with marker strings for subject, addresses and body, then assert none is in the log.
- Frontend: `open-thread` leaves search and Drafts and opens the thread; Diagnostics renders a denied permission and a failed action.

Manual, on a signed bundle in `/Applications`, with a test account:

1. First run shows the permission prompt; deny, then allow in System Settings; Diagnostics follows.
2. New mail with the window visible, hidden, and minimised: notification within 10 s.
3. Click with the app hidden, and after Cmd+Q.
4. Hidden for 1 hour on battery: a new mail still arrives within 10 s (`pmset -g assertionslog` shows the activity; idle sleep still works).
5. Sleep for 30 minutes, wake: mail sent meanwhile is notified once.
6. Locked screen, with previews on and off.
7. Cmd+W, Dock click, tray Open, Quit.
8. Open at login, restart the Mac: no window, tray present, one instance after opening the app by hand.
9. Rebuild and replace the app: permission and login item survive.

## Tasks

"After F3b" means the PR edits files F3b also changes (`state.rs`, `events.rs`, `App.svelte`, the scheduler), so it starts from main once F3b is merged. `main.rs`, `commands.rs`, `service.rs` and `Cargo.toml` may also conflict; keep edits there to a few lines.

| Order | PR | Content | Main files | After F3b |
|---|---|---|---|---|
| 1 | Spike (no merge) | Signed bundle: post, click while hidden and quit, ad-hoc against a stable identity, rebuild; App Nap test. Result in `spike-results.md` | throwaway | no |
| 2 | New-mail category and reconnect | Categorise new UIDs before `NewMail`; `wake_now` reconnects | `sync/incremental.rs`, `sync/scheduler.rs`, `gmail/`, fake IMAP | **yes** |
| 3 | Tray and window lifecycle | Close-to-tray, Reopen, tray menu and count, Dock badge, `settings.json`, App Nap activity. Listens to the existing window events in Rust, so it needs no `state.rs` change | new `tray.rs`, `settings.rs`, `platform/macos`, `main.rs` | no |
| 4 | Autostart | Plugins for autostart and single instance, `--hidden`, check item. Needs 3 | `main.rs`, `tray.rs`, `Cargo.toml` | no |
| 5 | Notifications | Rules, `platform/macos` delegate, permission, withdraw, header lookup by id in `MailService`, `open-thread` in the UI, wake observer. Needs 1, 2, 3 | new `notify.rs`, `platform/macos`, `service.rs`, `App.svelte`, `state.rs` | **yes** |
| 6 | Logging | `tracing`, rotation, redaction test | `main.rs`, `state.rs`, core sync and outbox | **yes** |
| 7 | Diagnostics screen | Sync history, actions query, screen, sidebar and tray entry. Needs 3, 5, 6 | `Diagnostics.svelte`, `App.svelte`, `state.rs`, `commands.rs` | **yes** |
| 8 | Polish | Refresh on becoming visible, remember window size (`tauri-plugin-window-state`), signing and notification notes in the README, issues found in the trial week | `App.svelte`, `main.rs`, `README.md` | **yes** |

PRs 1, 3 and 4 can start now. After F3b: 2, then 5 and 6 in parallel, then 7 and 8.

## Sources

- [Tauri notification plugin](https://v2.tauri.app/plugin/notification/) and its [source](https://github.com/tauri-apps/plugins-workspace/tree/v2/plugins/notification)
- [`notify-rust` macOS backends](https://github.com/hoodie/notify-rust#readme)
- [Tauri autostart plugin](https://v2.tauri.app/plugin/autostart/), [system tray](https://v2.tauri.app/learn/system-tray/), [macOS signing](https://v2.tauri.app/distribute/sign/macos/)
- Apple: [asking permission to use notifications](https://developer.apple.com/documentation/usernotifications/asking-permission-to-use-notifications), [App Nap](https://developer.apple.com/library/archive/documentation/Performance/Conceptual/power_efficiency_guidelines_osx/AppNap.html)

Not verified by running anything: the whole macOS behaviour above (signature requirement, clicks after quit, App Nap effect). Task 1 covers it.
