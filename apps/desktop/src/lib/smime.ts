import { strings } from './strings';
import type { CardKey } from './api';
import { askPin } from './PinDialog.svelte';

/** The code of an S/MIME failure, or `null` for any other error. */
export function smimeCode(e: unknown): string | null {
  const text = String(e);
  return text.startsWith('smime:') ? text.slice(6) : null;
}

/** What went wrong, for the user. */
export function explain(e: unknown): string {
  const code = smimeCode(e);
  if (code === null) return String(e);
  const [name, ...rest] = code.split(':');
  const detail = rest.join(':');
  if (name === 'no-certificate') return strings.smime.noCertificate(detail);
  if (name === 'card') return strings.smime.card(detail);
  return (strings.smime.problems as Record<string, string>)[name] ?? strings.smime.card(name);
}

/** The user closed the question for the PIN. */
export const CANCELLED = Symbol('cancelled');

/**
 * Runs `run`, and asks for the PIN when the card wants it. A PIN goes to the
 * card only right after the user typed it: a few wrong ones lock the card.
 */
export async function withCard<T>(run: (key: CardKey) => Promise<T>): Promise<T> {
  let key: CardKey = { pin: null, pad: false };
  for (;;) {
    try {
      return await run(key);
    } catch (e) {
      const code = smimeCode(e);
      const wrong = code === 'wrong-pin' || code === 'last-pin';
      if (code !== 'pin' && code !== 'pin-pad' && !wrong) throw e;
      // At the reader the user can press cancel: do not start over by itself.
      const pad: boolean = code === 'pin-pad' || (wrong && key.pad);
      const answer = await askPin({ pad, problem: wrong ? explain(e) : null });
      if (answer === null) throw CANCELLED;
      key = { pin: pad ? null : answer, pad };
    }
  }
}
