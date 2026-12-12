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
