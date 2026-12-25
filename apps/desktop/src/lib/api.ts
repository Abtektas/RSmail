import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export interface Sender {
  name: string | null;
  /** Null when `From:` did not clearly name one address. */
  address: string | null;
  /** Shown when there is no address. */
  raw: string;
}

/** Of a thread, a message, a draft, a queued send or an action. It names its account too (`2-1885…`): pass it on as it is. */
export type Id = string;

/** Names an account. The first is 1. */
export type AccountNo = number;

export interface Account {
  number: AccountNo;
  email: string;
  /** `false`: its mail is here, but it could not be opened. Signing in again opens it. */
  open: boolean;
}

/** What removing an account would lose: subjects of drafts and of mails that wait to be sent, and a number of actions. */
export interface Unsent {
  drafts: string[];
  sends: string[];
  actions: number;
}

let shown: AccountNo = 1;
/** The account whose mail the window shows. Commands that name no id are for this one. */
export const shownAccount = () => shown;
export const showAccount = (account: AccountNo) => void (shown = account);

export interface Health {
  lastSuccessAt: number | null;
  connected: boolean;
  warning: string | null;
  pendingBodies: number;
  syncBusy: boolean;
  pendingOps: number;
  failedOps: number;
  problem: SyncProblem | null;
}

/** Why the last sync attempt failed; `null` once one succeeds. */
export type SyncProblem = { kind: 'signed_out' } | { kind: 'keychain'; detail: string } | { kind: 'failed'; detail: string };

export type View = 'primary' | 'promotions' | 'starred' | 'sent' | 'all' | 'spam' | 'trash';

/** What the main area shows: the threads of a view, or a page of its own. */
export type Page = 'list' | 'drafts' | 'diagnostics' | 'settings';

/** `google`: a Google client file is there. `appPassword`: the account uses one. `microsoft`: the account is there. */
export interface SignInWays {
  google: boolean;
  appPassword: boolean;
  microsoft: MicrosoftClient | null;
}

/** An app registration in Microsoft Entra ID. `tenant` may be empty: any organisation. */
export interface MicrosoftClient {
  client: string;
  tenant: string;
}

/** How the window looks; kept in `settings.json`. */
export interface Appearance {
  theme: 'system' | 'light' | 'dark';
  density: 'comfortable' | 'compact';
  textSize: 'small' | 'normal' | 'large';
  mailWidth: 'comfortable' | 'full';
}

/** Which version of a mail the frame shows. */
export interface Show {
  plain: boolean;
  images: boolean;
  /** The quoted history too; only a translation looks at it. */
  quotes: boolean;
}

/** What the bar over a mail in another language offers. Languages are BCP 47 codes. */
export interface Offer {
  source: string;
  target: string;
  /** `false`: macOS has to download a language first. */
  installed: boolean;
  /** Translate without asking. */
  always: boolean;
}

export type TranslationAnswer =
  | { kind: 'done'; subject: string; target: string }
  | { kind: 'notInstalled' | 'unsupported' | 'cancelled' };

/** The summary over a mail; `possible`: `summarize` can make one of about `room` characters, `onRequest` only after a click. */
export type Summary = { kind: 'none' } | { kind: 'possible'; onRequest: boolean; room: number } | { kind: 'done'; text: string };

/** How summaries are made. */
export interface SummarySettings {
  onRequest: boolean;
  /** Into the language mails are translated to. */
  translate: boolean;
  length: 'short' | 'normal' | 'long';
  /** From 300, 800 or 2000 letters. */
  mails: 'most' | 'longer' | 'longest';
}

/** Apple's model on this Mac. `off`: Apple Intelligence is off. */
export type SummaryModel = 'ready' | 'off' | 'loading' | 'unsupported';

/** `settings.json`. */
export interface Settings {
  notifications: boolean;
  showSenderAndSubject: boolean;
  notificationSound: boolean;
  appearance: Appearance;
  translation: TranslationSettings;
  summaries: boolean;
  summary: SummarySettings;
  alwaysShowImages: boolean;
  undoSendSecs: number;
  /** The PKCS#11 library the user chose; changed with `chooseCardLibrary`. */
  cardLibrary: string | null;
  /** Ask GitHub once a day for a new version. */
  lookForUpdates: boolean;
}

export type SettingsChange = Partial<Settings>;

/** What Settings needs of macOS. */
export interface Mac {
  /** Opens at login; not possible outside an app bundle. */
  login: boolean;
  loginPossible: boolean;
  language: string;
  version: string;
  /** `false`: this build does not look for new versions. */
  updates: boolean;
}

export interface NewVersion {
  version: string;
  /** `false`: the user installs it, from `page`. */
  installs: boolean;
  page: string;
}

/** What Roligmail keeps on this Mac. */
export interface Storage {
  messages: number;
  mailBytes: number;
  imageBytes: number;
  /** Mails with a kept summary or translation. */
  summaries: number;
  translations: number;
}

export type Kept = 'images' | 'summaries' | 'translations';

/** The id for `cancelSend`, and the seconds it can be used. */
export type Sending = [outboxId: Id, undoSecs: number];

export interface TranslationSettings {
  /** `null` follows macOS. */
  target: string | null;
  languages: Record<string, 'always' | 'never'>;
  /** For every other language; `null` asks. */
  others: 'always' | 'never' | null;
}

/** One entry of the user's `commands.toml`. */
export interface UserCommand {
  id: string;
  title: string;
  /** Such as `cmd+shift+u`. */
  key: string | null;
}

/** What a user's program answered. Show it as text only. */
export interface CommandOutput {
  ok: boolean;
  text: string;
  errorText: string;
}

/** A CSS variable of `theme.css`, without the dashes. */
export interface Token {
  name: string;
  value: string;
}

/** The folder an action works in. */
export type Scope = 'mail' | 'trash' | 'spam';

export type ActionName =
  | 'archive'
  | 'trash'
  | 'spam'
  | 'not_spam'
  | 'restore'
  | 'delete_forever'
  | 'mark_read'
  | 'mark_unread'
  | 'star'
  | 'unstar';

/** Spam and Trash views act in their own folder; every other view in All Mail. */
export function scopeOf(view: View): Scope {
  return view === 'spam' ? 'spam' : view === 'trash' ? 'trash' : 'mail';
}

export interface Counts {
  primary: number;
  promotions: number;
  spam: number;
}

export interface Thread {
  thrid: Id;
  lastDate: number;
  subject: string;
  participants: Sender[];
  unread: boolean;
  messageCount: number;
  snippet: string | null;
  hasAttachments: boolean;
  starred: boolean;
}

export interface Cursor {
  lastDate: number;
  thrid: Id;
}

export interface Message {
  msgid: Id;
  from: Sender;
  to: string[];
  cc: string[];
  date: number;
  snippet: string | null;
  hasAttachments: boolean;
  unread: boolean;
  starred: boolean;
  /** Not sent: a draft, here or from another device. */
  draft: boolean;
}

export interface ThreadDetail {
  thrid: Id;
  subject: string;
  scope: Scope;
  /** Oldest first. */
  messages: Message[];
}

export interface Attachment {
  idx: number;
  name: string;
  mime: string;
  size: number;
  /** Opening it needs a confirmation. */
  risky: boolean;
}

export interface BodyInfo {
  remoteCount: number;
  spam: boolean;
  attachments: Attachment[];
  /** The characters to keep free for a summary that will probably come. */
  summaryRoom: number | null;
  /** `null` for a mail without S/MIME. */
  security: Security | null;
}

/** What S/MIME says about a mail. */
export interface Security {
  encrypted: boolean;
  /** Its text can be shown. */
  open: boolean;
  signature: Signature | null;
  /** The code of an S/MIME part that cannot be read. */
  problem: string | null;
}

export interface Signature {
  trust: 'good' | 'unknown-issuer' | 'other-sender' | 'broken' | 'unsupported';
  name: string;
  email: string;
  issuer: string;
}

/** What the user did to unlock the smart card. */
export interface CardKey {
  pin: string | null;
  /** They type it at the reader. */
  pad: boolean;
}

export interface CardLibrary {
  path: string | null;
  chosen: boolean;
}

/** A certificate on the card. */
export interface OwnCertificate {
  name: string;
  emails: string[];
  issuer: string;
  /** Unix seconds. */
  until: number;
  signs: boolean;
  encrypts: boolean;
}

/** Someone that mail can be encrypted to. */
export interface Correspondent {
  email: string;
  name: string;
  issuer: string;
  until: number;
}

export interface Segment {
  text: string;
  hit: boolean;
}

export interface Hit {
  thrid: Id;
  msgid: Id;
  from: Sender;
  date: number;
  subject: Segment[];
  snippet: Segment[];
  hasAttachments: boolean;
}

export type DraftKind = 'new' | 'reply' | 'reply_all' | 'forward';

/** A file attached to a draft; `blob` names bytes already stored by the core. */
export interface AttachmentRef {
  blob: string;
  name: string;
  mime: string;
  size: number;
  /** Set for an image the body shows by `cid:`. */
  contentId?: string | null;
}

export interface DraftDto {
  /** Where it is written and sent from, also before it has an id. */
  account: AccountNo;
  /** `null` until first saved. */
  id: Id | null;
  kind: DraftKind;
  to: string[];
  cc: string[];
  bcc: string[];
  subject: string;
  html: string;
  text: string;
  inReplyTo: string | null;
  references: string | null;
  forwardOf: Id | null;
  attachments: AttachmentRef[];
  updatedAt: number;
  /** The saved revision this copy started from; 0 before the first save. */
  rev: number;
  /** Sender, if it is not the account address. */
  from: string | null;
  /** Sent or deleted in Gmail: it may have gone out already. */
  removed: boolean;
  /** S/MIME, with the smart card of the user. */
  sign: boolean;
  /** S/MIME; such a draft stays on this computer. */
  encrypt: boolean;
}

export interface DraftSummary {
  id: Id;
  kind: DraftKind;
  to: string[];
  subject: string;
  preview: string;
  attachments: number;
  updatedAt: number;
  rev: number;
  /** Gmail has the latest content. */
  /** It will be encrypted, so the server does not get it. */
  local: boolean;
  synced: boolean;
  /** Why Gmail refused it. */
  syncError: string | null;
}

/** One report of the background sync. */
export interface SyncEvent {
  at: number;
  problem: SyncProblem | null;
  warning: string | null;
  pendingBodies: number;
}

/** An action or a send that has not reached Gmail. */
export interface Unfinished {
  kind: string;
  /** Failed for good; otherwise it waits or runs. */
  failed: boolean;
  createdAt: number;
  attempts: number;
  /** Text from a server: never render it as HTML. */
  error: string | null;
}

export type Permission = 'unavailable' | 'not_asked' | 'denied' | 'allowed' | 'unknown';

export interface Diagnostics {
  health: Health;
  /** Newest first. */
  history: SyncEvent[];
  actions: Unfinished[];
  notifications: Permission;
  version: string;
}

/** Where a clicked notification or the tray menu leads. */
export type Target = { kind: 'thread'; account: AccountNo; thrid: Id } | { kind: 'primary'; account: AccountNo } | { kind: 'account'; account: AccountNo } | { kind: 'diagnostics' };

/** Events come from every account; most name theirs. */
export interface OfAccount {
  account: AccountNo;
}
export type SyncStatus = Health & { account: AccountNo };
export interface SyncBusy {
  account: AccountNo;
  busy: boolean;
}

export type EventName =
  | 'threads-changed'
  | 'new-mail'
  | 'sync-status'
  | 'sync-busy'
  | 'op-failed'
  | 'sent'
  | 'send-failed'
  | 'send-retrying'
  | 'outbox-changed'
  | 'drafts-changed'
  | 'open-target'
  | 'settings-changed'
  | 'menu-command'
  | 'update-progress'
  | 'save-now';

/** The window's offset from UTC in seconds, for quote lines. */
const tzOffset = () => -new Date().getTimezoneOffset() * 60;

export const api = {
  accounts: () => invoke<Account[]>('accounts'),
  /** `account`: sign in to that one again; `null` adds one. Here and in the next two. */
  signIn: (account: AccountNo | null) => invoke<Account>('sign_in', { account }),
  signInWays: (account: AccountNo | null) => invoke<SignInWays>('sign_in_ways', { account }),
  signInAppPassword: (account: AccountNo | null, email: string, password: string) =>
    invoke<Account>('sign_in_app_password', { account, email, password }),
  signInMicrosoft: (account: AccountNo | null, { client, tenant }: MicrosoftClient) =>
    invoke<Account>('sign_in_microsoft', { account, client, tenant }),
  unsent: (account: AccountNo) => invoke<Unsent>('unsent', { account }),
  /** Deletes its sign-in and its mail on this Mac. Ask the user first. */
  removeAccount: (account: AccountNo) => invoke<void>('remove_account', { account }),
  health: (account: AccountNo = shown) => invoke<Health>('health', { account }),
  unreadCounts: () => invoke<Counts>('unread_counts', { account: shown }),
  /** With `unread`, only conversations with unread mail, and those named in it. */
  listThreads: (view: View, cursor: Cursor | null, limit: number, unread: Id[] | null) =>
    invoke<Thread[]>('list_threads', { account: shown, view, cursor, limit, unread }),
  getThread: (thrid: Id) => invoke<ThreadDetail>('get_thread', { thrid }),
  star: (msgid: Id, on: boolean) => invoke<void>('star', { msgid, on }),
  act: (thrid: Id, scope: Scope, action: ActionName) => invoke<Id[]>('act', { thrid, scope, action }),
  undo: (token: Id[]) => invoke<void>('undo', { token }),
  markRead: (thrid: Id) => invoke<void>('mark_read', { thrid }),
  loadBody: (msgid: Id) => invoke<BodyInfo>('load_body', { msgid }),
  /** In the account of the mail `msgid`. */
  allowSender: (msgid: Id, sender: string) => invoke<void>('allow_sender', { msgid, sender }),
  openLink: (url: string) => invoke<void>('open_link', { url }),
  searchLocal: (q: string, limit: number) => invoke<Hit[]>('search_local', { account: shown, q, limit }),
  searchServer: (q: string, limit: number, exclude: Id[]) =>
    invoke<Hit[]>('search_server', { account: shown, q, limit, exclude }),
  /** Rust refuses a `risky` file that is not `confirmed`. */
  openAttachment: (msgid: Id, idx: number, confirmed: boolean) =>
    invoke<void>('open_attachment', { msgid, idx, confirmed }),
  saveAttachment: (msgid: Id, idx: number) => invoke<string | null>('save_attachment', { msgid, idx }),
  saveDraft: (draft: DraftDto) => invoke<DraftDto>('save_draft', { draft }),
  /** Another account sends it from now on. Returns the draft as it is there; after an error it is where it was. */
  moveDraft: (id: Id, rev: number, to: AccountNo) => invoke<DraftDto>('move_draft', { id, rev, to }),
  getDraft: (id: Id) => invoke<DraftDto | null>('get_draft', { id }),
  listDrafts: () => invoke<DraftSummary[]>('list_drafts', { account: shown }),
  /** Every open draft is saved, as `save-now` asked: the app may quit. */
  quitReady: () => invoke<void>('quit_ready'),
  /** The compose panel closed: the draft goes to Gmail now. */
  draftClosed: (id: Id) => invoke<void>('draft_closed', { id }),
  /** The draft behind a message with `draft` set; `null` if it was not read yet. */
  draftOfMessage: (msgid: Id) => invoke<DraftDto | null>('draft_of_message', { msgid }),
  /** Stores a pasted image for a draft of `account`. The bytes travel as they are, not as JSON. */
  addInlineImage: (account: AccountNo, bytes: Uint8Array) =>
    invoke<AttachmentRef>('add_inline_image', bytes, { headers: { account: String(account) } }),
  /** Refused if Gmail's version replaced revision `rev`. */
  discardDraft: (id: Id, rev: number) => invoke<void>('discard_draft', { id, rev }),
  newReply: (msgid: Id, all: boolean) =>
    invoke<DraftDto>('new_reply', { msgid, all, tzOffset: tzOffset() }),
  newForward: (msgid: Id) => invoke<DraftDto>('new_forward', { msgid, tzOffset: tzOffset() }),
  /** `account`: that of the draft, here and below. */
  attachFiles: (account: AccountNo, paths: string[]) => invoke<AttachmentRef[]>('attach_files', { account, paths }),
  pickAttachments: (account: AccountNo) => invoke<AttachmentRef[]>('pick_attachments', { account }),
  /** Queues revision `rev` of the draft; returns the outbox id for `cancelSend`. */
  /** `again`: the user confirmed sending a draft that was sent or deleted in Gmail. */
  /** `key` unlocks the card for a mail to be signed. */
  send: (draftId: Id, rev: number, again: boolean, key: CardKey = { pin: null, pad: false }) =>
    invoke<Sending>('send', { draftId, rev, again, key }),
  /** Fails with `smime:pin` when the card wants its PIN. */
  openEncrypted: (msgid: Id, key: CardKey) => invoke<void>('open_encrypted', { msgid, key }),
  trustSigner: (msgid: Id) => invoke<void>('trust_signer', { msgid }),
  cardLibrary: () => invoke<CardLibrary>('card_library'),
  /** Opens a system dialog; `false` when the user cancels. */
  chooseCardLibrary: () => invoke<boolean>('choose_card_library'),
  resetCardLibrary: () => invoke<void>('reset_card_library'),
  cardCertificates: () => invoke<OwnCertificate[]>('card_certificates'),
  correspondents: (account: AccountNo) => invoke<Correspondent[]>('correspondents', { account }),
  forgetCorrespondent: (account: AccountNo, email: string) =>
    invoke<void>('forget_correspondent', { account, email }),
  /** Opens a system dialog; returns the addresses of the certificate. */
  addCertificate: (account: AccountNo) => invoke<string[]>('add_certificate', { account }),
  cancelSend: (outboxId: Id) => invoke<boolean>('cancel_send', { outboxId }),
  addressSuggestions: (account: AccountNo, prefix: string) =>
    invoke<string[]>('address_suggestions', { account, prefix }),
  /** Tells the shell which thread is shown: its new mail needs no notification. */
  threadOpen: (thrid: Id | null) => invoke<void>('thread_open', { thrid }),
  /** What the last click on a notification or in the tray opens; `null` if none waits. */
  takeTarget: () => invoke<Target | null>('take_target'),
  diagnostics: (account: AccountNo) => invoke<Diagnostics>('diagnostics', { account }),
  /** Rejects when no sync runs in this process. */
  syncNow: (account: AccountNo) => invoke<void>('sync_now', { account }),
  showLogFile: () => invoke<void>('show_log_file'),
  settings: () => invoke<[Settings, Mac]>('settings'),
  /** Applies at once; rejects when the change could not be saved. */
  changeSettings: (change: SettingsChange) => invoke<void>('change_settings', { change }),
  setOpenAtLogin: (on: boolean) => invoke<void>('set_open_at_login', { on }),
  notificationPermission: () => invoke<Permission>('notification_permission'),
  allowedSenders: (account: AccountNo) => invoke<string[]>('allowed_senders', { account }),
  forgetSender: (account: AccountNo, sender: string) => invoke<void>('forget_sender', { account, sender }),
  storage: (account: AccountNo) => invoke<Storage>('storage', { account }),
  /** Deletes what comes back when it is needed. */
  clearKept: (account: AccountNo, what: Kept) => invoke<void>('clear_kept', { account, what }),
  showDataFolder: () => invoke<void>('show_data_folder'),
  openNotificationSettings: () => invoke<void>('open_notification_settings'),
  /** `text`: what the frame of the mail shows; without it only a kept summary is found. */
  summary: (msgid: Id, text: string | null) => invoke<Summary>('summary', { msgid, text }),
  summarize: (msgid: Id, text: string) => invoke<string | null>('summarize', { msgid, text }),
  stopSummary: (msgid: Id) => invoke<void>('stop_summary', { msgid }),
  summaryModel: () => invoke<SummaryModel>('summary_model'),
  openModelSettings: () => invoke<void>('open_model_settings'),
  /** `null`: nothing to offer for this mail. */
  translationOffer: (msgid: Id) => invoke<Offer | null>('translation_offer', { msgid }),
  /** After `done` the frame can load the mail with `lang=<target>`. */
  translate: (msgid: Id, show: Show) => invoke<TranslationAnswer>('translate', { msgid, show }),
  stopTranslation: (msgid: Id) => invoke<void>('stop_translation', { msgid }),
  translationSettings: () => invoke<TranslationSettings>('translation_settings'),
  setTranslationSettings: (translation: TranslationSettings) =>
    invoke<void>('change_settings', { change: { translation } }),
  /** Those this Mac can translate now into the user's own language. */
  installedLanguages: (languages: string[]) => invoke<string[]>('installed_languages', { languages }),
  openLanguageSettings: () => invoke<void>('open_language_settings'),
  /** `null`: this is the newest. Rejects with a sentence, like the next one. */
  newVersion: () => invoke<NewVersion | null>('new_version'),
  /** Restarts Roligmail when it is through. */
  installUpdate: () => invoke<void>('install_update'),
  /** The usable commands, and a sentence on each mistake in the file. */
  userCommands: () => invoke<[UserCommand[], string[]]>('user_commands'),
  /** `null`: the user did not agree to run it. Rejects with a sentence. */
  runUserCommand: (msgid: Id, id: string) => invoke<CommandOutput | null>('run_user_command', { msgid, id }),
  cancelUserCommand: () => invoke<void>('cancel_user_command'),
  /** Rejects with a list of sentences. */
  userTheme: () => invoke<{ light: Token[]; dark: Token[]; sizes: Token[] }>('user_theme'),
  showCustomFolder: () => invoke<void>('show_custom_folder'),
  /** Files dropped on the window, as paths (the bytes stay on disk). */
  onFileDrop: async (cb: (paths: string[]) => void): Promise<UnlistenFn> => {
    const { getCurrentWebview } = await import('@tauri-apps/api/webview');
    return getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === 'drop') cb(e.payload.paths);
    });
  },
};

export function onEvent<T>(name: EventName, cb: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(name, (e) => cb(e.payload));
}
