import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

/** Gmail ids exceed 2^53, so they travel as strings. */
export type Id = string;

export interface Health {
  lastSuccessAt: number | null;
  connected: boolean;
  warning: string | null;
  pendingBodies: number;
  syncBusy: boolean;
}

export type View = 'primary' | 'promotions' | 'sent' | 'all' | 'spam' | 'trash';

export interface Counts {
  primary: number;
  promotions: number;
  spam: number;
}

export interface Thread {
  thrid: Id;
  lastDate: number;
  subject: string;
  participants: string;
  unread: boolean;
  messageCount: number;
  snippet: string | null;
  hasAttachments: boolean;
}

export interface Cursor {
  lastDate: number;
  thrid: Id;
}

export type EventName = 'threads-changed' | 'new-mail' | 'sync-status' | 'auth-required' | 'sync-busy';

export const api = {
  account: () => invoke<string | null>('account'),
  signIn: () => invoke<string>('sign_in'),
  health: () => invoke<Health>('health'),
  unreadCounts: () => invoke<Counts>('unread_counts'),
  listThreads: (view: View, cursor: Cursor | null, limit: number) =>
    invoke<Thread[]>('list_threads', { view, cursor, limit }),
};

export function onEvent<T>(name: EventName, cb: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(name, (e) => cb(e.payload));
}
