import { derived, get, writable } from 'svelte/store';
import { api, type Account, type AccountNo, type Unsent } from './api';
import { closeComposer, composer, saveAll } from './composeStore';
import { confirm } from './ConfirmDialog.svelte';
import { strings } from './strings';
import { showToast } from './toast';

/** Every account on this Mac, in order. */
export const accounts = writable<Account[]>([]);

/** Those whose mail can be shown. */
export const openAccounts = derived(accounts, (all) => all.filter((a) => a.open));

/** The sign-in over the window: `again` for that account, or `null` for a new one. */
export const signingIn = writable<{ again: Account | null } | null>(null);

export async function loadAccounts(): Promise<Account[]> {
  const all = await api.accounts();
  accounts.set(all);
  return all;
}

/** Up to three subjects, and how many more. */
function named(subjects: string[]): string {
  const first = subjects.slice(0, 3).map((s) => `“${s || strings.noSubject}”`);
  const more = subjects.length - first.length;
  return first.join(', ') + (more ? strings.accounts.andMore(more) : '');
}

export function removalText(email: string, left: Unsent | null): string {
  const text = strings.accounts;
  if (!left) return `${text.removeBody(email)} ${text.lostUnknown}`;
  const lost = [
    left.sends.length && text.lostSends(left.sends.length, named(left.sends)),
    left.drafts.length && text.lostDrafts(left.drafts.length, named(left.drafts)),
    left.actions && text.lostActions(left.actions),
  ].filter(Boolean);
  return [text.removeBody(email), ...(lost.length ? [text.lost(lost.join('; '))] : [])].join(' ');
}

/** Asks, then removes the account from this Mac. `false`: the user kept it. Rejects with a sentence.
 * `started` is called after the yes. */
export async function removeAccount(account: Account, started = () => {}): Promise<boolean> {
  // What is being typed counts too.
  await saveAll();
  const left = await api.unsent(account.number).catch(() => null);
  const text = strings.accounts;
  const ok = await confirm({ title: text.removeTitle, body: removalText(account.email, left), ok: text.remove });
  if (!ok) return false;
  started();
  if (get(composer)?.draft.account === account.number) closeComposer();
  try {
    await api.removeAccount(account.number);
  } catch (e) {
    // The account is gone, and Settings may be with it.
    if (e === 'not-deleted') showToast(text.notDeleted, null, { ms: 15_000 });
    else throw e === 'sync-busy' ? text.syncBusy : String(e);
  } finally {
    await loadAccounts();
  }
  return true;
}

export const emailOf = (all: Account[], number: AccountNo) => all.find((a) => a.number === number)?.email;
