import { get } from 'svelte/store';
import { api } from './api';
import { actionError, perform, performReporting } from './actions';
import { toastState, hideToast } from './toast';

afterEach(() => {
  vi.restoreAllMocks();
  hideToast();
});

test('perform_shows_toast_for_undoable', async () => {
  vi.spyOn(api, 'act').mockResolvedValue(['t']);
  await perform('th', 'mail', 'archive');
  expect(get(toastState)).toEqual({ text: 'Conversation archived.', token: ['t'] });
});

test('perform_no_toast_for_mark_read', async () => {
  vi.spyOn(api, 'act').mockResolvedValue([]);
  await perform('th', 'mail', 'mark_read');
  expect(get(toastState)).toBeNull();
});

test('perform_rejection_propagates_without_toast', async () => {
  vi.spyOn(api, 'act').mockRejectedValue(new Error('x'));
  await expect(perform('th', 'mail', 'trash')).rejects.toThrow('x');
  expect(get(toastState)).toBeNull();
});

test('row_rejection_sets_action_error', async () => {
  actionError.set(null);
  vi.spyOn(api, 'act').mockRejectedValue(new Error('x'));
  expect(await performReporting('th', 'mail', 'mark_unread', 'Hello')).toBe(false);
  expect(get(actionError)).toEqual({ text: 'Couldn\'t mark unread “Hello”. Nothing changed.' });
  expect(get(toastState)).toBeNull();
});

test('perform_no_toast_when_nothing_picked', async () => {
  vi.spyOn(api, 'act').mockResolvedValue([]);
  expect(await perform('th', 'mail', 'archive')).toBe(true);
  expect(get(toastState)).toBeNull();
});
