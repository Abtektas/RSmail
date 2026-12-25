import { writable } from 'svelte/store';
import { api, type ActionName, type Id, type Scope } from './api';
import { confirmDelete } from './ConfirmDialog.svelte';
import { strings } from './strings';
import { showToast } from './toast';

export function rowActions(scope: Scope, unread: boolean, starred: boolean): ActionName[] {
  if (scope === 'trash') return ['restore', 'delete_forever'];
  if (scope === 'spam') return ['not_spam', 'delete_forever'];
  return [starred ? 'unstar' : 'star', 'archive', 'trash', unread ? 'mark_read' : 'mark_unread'];
}

export function menuActions(scope: Scope, unread: boolean, starred: boolean): ActionName[] {
  const rows = rowActions(scope, unread, starred);
  return scope === 'mail' ? [...rows, 'spam'] : rows;
}

export function toolbarActions(scope: Scope): ActionName[] {
  if (scope === 'trash') return ['restore', 'delete_forever', 'mark_unread'];
  if (scope === 'spam') return ['not_spam', 'delete_forever', 'mark_unread'];
  return ['archive', 'spam', 'trash', 'mark_unread'];
}

export function undoable(a: ActionName): boolean {
  return a === 'archive' || a === 'trash' || a === 'spam' || a === 'restore' || a === 'not_spam' || a === 'unstar';
}

/**
 * Run an action. A rejected `api.act` propagates to the caller and shows no toast.
 * An empty token (nothing to act on) shows no toast either: its Undo would do nothing.
 * Resolves `false` when the user cancelled the delete-forever dialog and nothing was sent.
 */
export async function perform(thrid: Id, scope: Scope, action: ActionName): Promise<boolean> {
  if (action === 'delete_forever' && !(await confirmDelete())) return false;
  const token = await api.act(thrid, scope, action);
  if (undoable(action) && token.length > 0) {
    showToast(strings.toasts[action as keyof typeof strings.toasts], token);
  }
  return true;
}

/** A failed action for the banner to show; `null` when there is none. */
export const actionError = writable<{ text: string } | null>(null);

/** Banner text for a failed action; `kind` is an action name or the core op kind (`not_spam`, `delete_forever`). */
export function failureText(kind: string, subject: string): string {
  return strings.actionFailed(kind.replaceAll('_', ' '), subject);
}

export function reportActionError(action: ActionName, subject: string) {
  actionError.set({ text: failureText(action, subject) });
}

/** `perform` for the UI: a rejection becomes `actionError`. True only when the action was sent (false on failure or cancel). */
export async function performReporting(
  thrid: Id,
  scope: Scope,
  action: ActionName,
  subject: string,
): Promise<boolean> {
  try {
    return await perform(thrid, scope, action);
  } catch {
    reportActionError(action, subject);
    return false;
  }
}
