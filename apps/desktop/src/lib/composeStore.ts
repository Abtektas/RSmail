import { writable } from 'svelte/store';
import { api, type DraftDto, type Id, type Sending } from './api';
import { splitQuote } from './compose';
import { actionError } from './actions';
import { strings } from './strings';
import { showToast } from './toast';

/**
 * The one compose panel. Opening another replaces it; the panel being
 * replaced saves itself as a draft. `n` makes each opening a new panel.
 */
export const composer = writable<{ draft: DraftDto; quote: string; n: number; caret?: number | null } | null>(null);
let opened = 0;

/** `caret` is for a panel that is shown again: where the cursor was, or `null` if it was elsewhere. */
export function openComposer(draft: DraftDto, caret?: number | null) {
  composer.set({ draft, quote: splitQuote(draft.html).quote, n: ++opened, caret });
}

/** Every open compose panel, also a reply box in a thread. */
export const panels = new Set<Panel>();
type Panel = {
  id: () => Id | null;
  focus: () => void;
  focused: () => boolean;
  save: () => Promise<void>;
  discard: () => Promise<void>;
};

/** Before the app quits: saves every open panel, whatever fails. */
export async function saveAll(): Promise<void> {
  // An address counts once its field loses the focus.
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  await Promise.allSettled([...panels].map((p) => p.save()));
}

/** Whether files dropped on the window go to this panel: one only, the one in use or else the newest. */
export const takesDrop = (p: Panel) => p === ([...panels].find((q) => q.focused()) ?? [...panels].at(-1));

export const panelOf = (id: Id | null) => [...panels].find((p) => p.id() === id);

/** Opens a saved draft. If a panel has it already, that one may hold newer text: go there. */
export function openSaved(draft: DraftDto) {
  const open = panelOf(draft.id);
  if (open) open.focus();
  else openComposer(draft);
}

export function closeComposer() {
  composer.set(null);
}

/** "Sending… Undo" for as long as it can be undone. Undo puts the draft back in a panel. */
export function showSendToast([outboxId, undoSecs]: Sending, draftId: Id) {
  showToast(strings.sendingUndo, null, {
    ms: undoSecs * 1000,
    undo: async () => {
      if (!(await api.cancelSend(outboxId))) {
        showToast(strings.alreadySent, null);
        return;
      }
      const d = await api.getDraft(draftId);
      if (d) openComposer(d);
    },
  });
}

/** Queues a saved draft and shows the send toast. */
export async function sendDraft(draftId: Id, rev: number): Promise<void> {
  try {
    showSendToast(await api.send(draftId, rev, false), draftId);
  } catch (e) {
    actionError.set({ text: String(e) });
  }
}
