import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

/** Gmail ids exceed 2^53, so they travel as strings. */
export interface Sender {
  name: string | null;
  /** Null when `From:` did not clearly name one address. */
  address: string | null;
  /** Shown when there is no address. */
  raw: string;
}

export type Id = string;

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

export type View = 'primary' | 'promotions' | 'sent' | 'all' | 'spam' | 'trash';

/** What the main area shows: the threads of a view, or a page of its own. */
export type Page = 'list' | 'drafts' | 'diagnostics' | 'settings';

/** `google`: a Google client file is there. `appPassword`: the open account uses one. */
export interface SignInWays {
  google: boolean;
  appPassword: boolean;
}

/** How the window looks; kept in `settings.json`. */
export interface Appearance {
  theme: 'system' | 'light' | 'dark';
  density: 'comfortable' | 'compact';
  textSize: 'small' | 'normal' | 'large';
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

/** The summary over a mail; `possible`: `summarize` can make one. */
export type Summary = { kind: 'none' | 'possible' } | { kind: 'done'; text: string };

export interface TranslationSettings {
  /** `null` follows macOS. */
  target: string | null;
  languages: Record<string, 'always' | 'never'>;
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
  | 'mark_unread';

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
}

export interface BodyInfo {
  remoteCount: number;
  spam: boolean;
  attachments: Attachment[];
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
export type Target = { kind: 'thread'; thrid: Id } | { kind: 'primary' } | { kind: 'diagnostics' };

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
  | 'menu-command';

/** The window's offset from UTC in seconds, for quote lines. */
const tzOffset = () => -new Date().getTimezoneOffset() * 60;

export const api = {
  account: () => invoke<string | null>('account'),
  signIn: () => invoke<string>('sign_in'),
  signInWays: () => invoke<SignInWays>('sign_in_ways'),
  signInAppPassword: (email: string, password: string) =>
    invoke<string>('sign_in_app_password', { email, password }),
  health: () => invoke<Health>('health'),
  unreadCounts: () => invoke<Counts>('unread_counts'),
  listThreads: (view: View, cursor: Cursor | null, limit: number) =>
    invoke<Thread[]>('list_threads', { view, cursor, limit }),
  getThread: (thrid: Id) => invoke<ThreadDetail>('get_thread', { thrid }),
  act: (thrid: Id, scope: Scope, action: ActionName) => invoke<Id[]>('act', { thrid, scope, action }),
  undo: (token: Id[]) => invoke<void>('undo', { token }),
  markRead: (thrid: Id) => invoke<void>('mark_read', { thrid }),
  loadBody: (msgid: Id) => invoke<BodyInfo>('load_body', { msgid }),
  allowSender: (sender: string) => invoke<void>('allow_sender', { sender }),
  openLink: (url: string) => invoke<void>('open_link', { url }),
  searchLocal: (q: string, limit: number) => invoke<Hit[]>('search_local', { q, limit }),
  searchServer: (q: string, limit: number, exclude: Id[]) =>
    invoke<Hit[]>('search_server', { q, limit, exclude }),
  openAttachment: (msgid: Id, idx: number) => invoke<void>('open_attachment', { msgid, idx }),
  saveAttachment: (msgid: Id, idx: number) => invoke<string | null>('save_attachment', { msgid, idx }),
  saveDraft: (draft: DraftDto) => invoke<DraftDto>('save_draft', { draft }),
  getDraft: (id: Id) => invoke<DraftDto | null>('get_draft', { id }),
  listDrafts: () => invoke<DraftSummary[]>('list_drafts'),
  /** The compose panel closed: the draft goes to Gmail now. */
  draftClosed: (id: Id) => invoke<void>('draft_closed', { id }),
  /** The draft behind a message with `draft` set; `null` if it was not read yet. */
  draftOfMessage: (msgid: Id) => invoke<DraftDto | null>('draft_of_message', { msgid }),
  /** Stores a pasted image. The bytes travel as they are, not as JSON. */
  addInlineImage: (bytes: Uint8Array) => invoke<AttachmentRef>('add_inline_image', bytes),
  /** Refused if Gmail's version replaced revision `rev`. */
  discardDraft: (id: Id, rev: number) => invoke<void>('discard_draft', { id, rev }),
  newReply: (msgid: Id, all: boolean) =>
    invoke<DraftDto>('new_reply', { msgid, all, tzOffset: tzOffset() }),
  newForward: (msgid: Id) => invoke<DraftDto>('new_forward', { msgid, tzOffset: tzOffset() }),
  attachFiles: (paths: string[]) => invoke<AttachmentRef[]>('attach_files', { paths }),
  pickAttachments: () => invoke<AttachmentRef[]>('pick_attachments'),
  /** Queues revision `rev` of the draft; returns the outbox id for `cancelSend`. */
  /** `again`: the user confirmed sending a draft that was sent or deleted in Gmail. */
  send: (draftId: Id, rev: number, again: boolean) => invoke<Id>('send', { draftId, rev, again }),
  cancelSend: (outboxId: Id) => invoke<boolean>('cancel_send', { outboxId }),
  addressSuggestions: (prefix: string) => invoke<string[]>('address_suggestions', { prefix }),
  /** Tells the shell which thread is shown: its new mail needs no notification. */
  threadOpen: (thrid: Id | null) => invoke<void>('thread_open', { thrid }),
  /** What the last click on a notification or in the tray opens; `null` if none waits. */
  takeTarget: () => invoke<Target | null>('take_target'),
  diagnostics: () => invoke<Diagnostics>('diagnostics'),
  /** Rejects when no sync runs in this process. */
  syncNow: () => invoke<void>('sync_now'),
  showLogFile: () => invoke<void>('show_log_file'),
  appearance: () => invoke<Appearance>('appearance'),
  /** Applies at once; rejects when the choice could not be saved. */
  setAppearance: (appearance: Appearance) => invoke<void>('set_appearance', { appearance }),
  openNotificationSettings: () => invoke<void>('open_notification_settings'),
  /** `text`: what the frame of the mail shows; without it only a kept summary is found. */
  summary: (msgid: Id, text: string | null) => invoke<Summary>('summary', { msgid, text }),
  summarize: (msgid: Id, text: string) => invoke<string | null>('summarize', { msgid, text }),
  stopSummary: (msgid: Id) => invoke<void>('stop_summary', { msgid }),
  /** Whether summaries are on, and whether this Mac can make them now. */
  summarySettings: () => invoke<[boolean, boolean]>('summary_settings'),
  setSummaries: (on: boolean) => invoke<void>('set_summaries', { on }),
  /** `null`: nothing to offer for this mail. */
  translationOffer: (msgid: Id) => invoke<Offer | null>('translation_offer', { msgid }),
  /** After `done` the frame can load the mail with `lang=<target>`. */
  translate: (msgid: Id, show: Show) => invoke<TranslationAnswer>('translate', { msgid, show }),
  stopTranslation: (msgid: Id) => invoke<void>('stop_translation', { msgid }),
  /** The choices, and the language of macOS. */
  translationSettings: () => invoke<[TranslationSettings, string]>('translation_settings'),
  setTranslationSettings: (translation: TranslationSettings) =>
    invoke<void>('set_translation_settings', { translation }),
  openLanguageSettings: () => invoke<void>('open_language_settings'),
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
