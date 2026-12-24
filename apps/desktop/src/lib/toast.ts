import { writable } from 'svelte/store';
import { actionError } from './actions';
import { api, type Id } from './api';
import { strings } from './strings';

export const TOAST_MS = 5000;

/** `token` undoes a mailbox action; `undo` undoes anything else (a send). */
export type ToastState = { text: string; token: Id[] | null; undo?: () => Promise<void> } | null;

export const toastState = writable<ToastState>(null);

let timer: ReturnType<typeof setTimeout> | undefined;
let current: ToastState = null;
let end = 0;
/** Sends that can still be undone, under the toast that shows. */
let under: { toast: ToastState; end: number }[] = [];

function set(t: ToastState, ms = 0) {
  clearTimeout(timer);
  current = t;
  end = Date.now() + ms;
  toastState.set(t);
  if (t) timer = setTimeout(hideToast, ms);
}

/** Show a toast. A new toast replaces the old one, but a send that can still be undone comes back after it. */
export function showToast(
  text: string,
  token: Id[] | null,
  opts: { undo?: () => Promise<void>; ms?: number } = {},
) {
  if (current?.undo && end > Date.now()) under.push({ toast: current, end });
  set({ text, token, undo: opts.undo }, opts.ms ?? TOAST_MS);
}

export function hideToast() {
  under = under.filter((u) => u.end > Date.now());
  const back = under.pop();
  set(back?.toast ?? null, back && back.end - Date.now());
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
