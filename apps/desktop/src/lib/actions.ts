import { writable } from 'svelte/store';
import { api, type ActionName, type Id, type Scope } from './api';
import { confirmDelete } from './ConfirmDialog.svelte';
import { strings } from './strings';
import { showToast } from './toast';

export function rowActions(scope: Scope, unread: boolean): ActionName[] {
  if (scope === 'trash') return ['restore', 'delete_forever'];
  if (scope === 'spam') return ['not_spam', 'delete_forever'];
  return ['archive', 'trash', unread ? 'mark_read' : 'mark_unread'];
}

export function menuActions(scope: Scope, unread: boolean): ActionName[] {
  const rows = rowActions(scope, unread);
  return scope === 'mail' ? [...rows, 'spam'] : rows;
}

export function toolbarActions(scope: Scope): ActionName[] {
  if (scope === 'trash') return ['restore', 'delete_forever', 'mark_unread'];
  if (scope === 'spam') return ['not_spam', 'delete_forever', 'mark_unread'];
  return ['archive', 'spam', 'trash', 'mark_unread'];
}

export function undoable(a: ActionName): boolean {
  return a === 'archive' || a === 'trash' || a === 'spam' || a === 'restore' || a === 'not_spam';
}

/** Run an action. A rejected `api.act` propagates to the caller and shows no toast. */
export async function perform(thrid: Id, scope: Scope, action: ActionName): Promise<void> {
  if (action === 'delete_forever' && !(await confirmDelete())) return;
  const token = await api.act(thrid, scope, action);
  if (undoable(action)) showToast(strings.toasts[action as keyof typeof strings.toasts], token);
}

/** A failed action for the banner to show; `null` when there is none. */
export const actionError = writable<{ text: string } | null>(null);

export function reportActionError(action: ActionName, subject: string) {
  actionError.set({ text: strings.actionFailed(action.replace('_', ' '), subject) });
}

/** `perform` for a list row: a rejection becomes `actionError`. True when the call did not fail. */
export async function performReporting(
  thrid: Id,
  scope: Scope,
  action: ActionName,
  subject: string,
): Promise<boolean> {
  try {
    await perform(thrid, scope, action);
    return true;
  } catch {
    reportActionError(action, subject);
    return false;
  }
}
