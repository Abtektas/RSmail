import { scopeOf, type View } from './api';

test('scopeOf_maps_views_to_folders', () => {
  const cases: [View, string][] = [
    ['spam', 'spam'],
    ['trash', 'trash'],
    ['primary', 'mail'],
    ['promotions', 'mail'],
    ['sent', 'mail'],
    ['all', 'mail'],
  ];
  for (const [view, scope] of cases) expect(scopeOf(view)).toBe(scope);
});

import { rowActions, menuActions, toolbarActions, undoable, failureText } from './actions';

test('rowActions_per_scope', () => {
  expect(rowActions('mail', true, false)).toEqual(['star', 'archive', 'trash', 'mark_read']);
  expect(rowActions('mail', false, true)).toEqual(['unstar', 'archive', 'trash', 'mark_unread']);
  expect(rowActions('trash', true, true)).toEqual(['restore', 'delete_forever']);
  expect(rowActions('spam', false, true)).toEqual(['not_spam', 'delete_forever']);
});

test('menuActions_adds_spam_in_mail_only', () => {
  expect(menuActions('mail', true, false)).toEqual(['star', 'archive', 'trash', 'mark_read', 'spam']);
  expect(menuActions('trash', true, false)).toEqual(['restore', 'delete_forever']);
  expect(menuActions('spam', true, false)).toEqual(['not_spam', 'delete_forever']);
});

test('toolbarActions_per_scope', () => {
  expect(toolbarActions('mail')).toEqual(['archive', 'spam', 'trash', 'mark_unread']);
  expect(toolbarActions('trash')).toEqual(['restore', 'delete_forever', 'mark_unread']);
  expect(toolbarActions('spam')).toEqual(['not_spam', 'delete_forever', 'mark_unread']);
});

test('undoable_only_for_move_actions', () => {
  for (const a of ['archive', 'trash', 'spam', 'restore', 'not_spam'] as const) expect(undoable(a)).toBe(true);
  for (const a of ['mark_read', 'mark_unread', 'delete_forever', 'star'] as const) expect(undoable(a)).toBe(false);
  // It can clear several stars at once.
  expect(undoable('unstar')).toBe(true);
});

test('failed_restore_text_does_not_say_restored', () => {
  // "Couldn't restore … Restored." read as if the restore had worked.
  const text = failureText('restore', 'Hi');
  expect(text).toContain('restore');
  expect(text).not.toMatch(/restored/i);
});
