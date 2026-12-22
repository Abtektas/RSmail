import { writable } from 'svelte/store';
import { api, type DraftDto, type Id } from './api';
import { splitQuote } from './compose';
import { actionError } from './actions';
import { strings } from './strings';
import { SEND_UNDO_MS, showToast } from './toast';

/**
 * The one compose panel. Opening another replaces it; the panel being
 * replaced saves itself as a draft. `n` makes each opening a new panel.
 */
export const composer = writable<{ draft: DraftDto; quote: string; n: number } | null>(null);
let opened = 0;

export function openComposer(draft: DraftDto) {
  composer.set({ draft, quote: splitQuote(draft.html).quote, n: ++opened });
}

export function closeComposer() {
  composer.set(null);
}

/** "Sending… Undo" for the undo window. Undo puts the draft back in a panel. */
export function showSendToast(outboxId: Id, draftId: Id) {
  showToast(strings.sendingUndo, null, {
    ms: SEND_UNDO_MS,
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
export async function sendDraft(draftId: Id): Promise<void> {
  try {
    showSendToast(await api.send(draftId), draftId);
  } catch (e) {
    actionError.set({ text: String(e) });
  }
}
