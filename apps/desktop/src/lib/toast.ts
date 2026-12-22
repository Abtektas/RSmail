import { writable } from 'svelte/store';
import { actionError } from './actions';
import { api, type Id } from './api';
import { strings } from './strings';

export const TOAST_MS = 5000;
/** The send toast stays for the whole undo window. */
export const SEND_UNDO_MS = 10_000;

/** `token` undoes a mailbox action; `undo` undoes anything else (a send). */
export type ToastState = { text: string; token: Id[] | null; undo?: () => Promise<void> } | null;

export const toastState = writable<ToastState>(null);

let timer: ReturnType<typeof setTimeout> | undefined;
let current: ToastState = null;

function set(t: ToastState) {
  current = t;
  toastState.set(t);
}

/** Show a toast. A new toast replaces the old one and cancels its timer. */
export function showToast(
  text: string,
  token: Id[] | null,
  opts: { undo?: () => Promise<void>; ms?: number } = {},
) {
  clearTimeout(timer);
  set({ text, token, undo: opts.undo });
  timer = setTimeout(hideToast, opts.ms ?? TOAST_MS);
}

export function hideToast() {
  clearTimeout(timer);
  set(null);
}

/** Undo the shown toast's action. A second call finds the toast gone and does nothing. A failed undo shows in the banner. */
export async function undoLatest() {
  const t = current;
  if (!t?.token && !t?.undo) return;
  hideToast();
  try {
    if (t.undo) await t.undo();
    else if (t.token) await api.undo(t.token);
  } catch {
    actionError.set({ text: strings.undoFailed });
  }
}
