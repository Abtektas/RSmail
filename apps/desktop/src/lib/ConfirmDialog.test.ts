import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api } from './api';
import { perform } from './actions';
import ConfirmDialog, { confirmDelete } from './ConfirmDialog.svelte';
import ThreadView from './ThreadView.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    await tick();
  }
};
const settled = (p: Promise<unknown>) => {
  let done = false;
  p.then(
    () => (done = true),
    () => (done = true),
  );
  return async () => (await flush(), done);
};

afterEach(async () => {
  // Close any dialog left open so tests stay independent.
  if (screen.queryByText(strings.cancel)) await fireEvent.click(screen.getByText(strings.cancel));
  vi.restoreAllMocks();
});

test('cancel_never_calls_act', async () => {
  const act = vi.spyOn(api, 'act').mockResolvedValue([]);
  render(ConfirmDialog);
  const p = perform('t', 'trash', 'delete_forever');
  const done = settled(p);
  await flush();
  expect(await done()).toBe(false);
  expect(act).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(strings.cancel));
  await p;
  expect(act).not.toHaveBeenCalled();
});

test('delete_calls_act_after_confirm', async () => {
  const act = vi.spyOn(api, 'act').mockResolvedValue([]);
  render(ConfirmDialog);
  const p = perform('t', 'trash', 'delete_forever');
  await flush();
  expect(act).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(strings.delete));
  await p;
  expect(act).toHaveBeenCalledWith('t', 'trash', 'delete_forever');
});

test('second_perform_waits_and_first_resolves_false', async () => {
  const act = vi.spyOn(api, 'act').mockResolvedValue([]);
  render(ConfirmDialog);
  const first = perform('a', 'trash', 'delete_forever');
  await flush();
  const second = perform('b', 'trash', 'delete_forever');
  await flush();
  await first;
  expect(act).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(strings.delete));
  await second;
  expect(act).toHaveBeenCalledTimes(1);
  expect(act).toHaveBeenCalledWith('b', 'trash', 'delete_forever');
});

test.each([
  ['esc', () => fireEvent.keyDown(document.body, { key: 'Escape' })],
  ['backdrop', () => fireEvent.click(document.querySelector('.scrim')!)],
  ['enter_on_cancel', () => fireEvent.keyDown(screen.getByText(strings.cancel), { key: 'Enter' })],
])('%s_resolves_false', async (_n, act) => {
  render(ConfirmDialog);
  const p = confirmDelete();
  await flush();
  if (_n === 'enter_on_cancel') expect(document.activeElement).toBe(screen.getByText(strings.cancel));
  await act();
  expect(await p).toBe(false);
  expect(screen.queryByText(strings.cancel)).toBeNull();
});

test('esc_closes_only_the_dialog', async () => {
  vi.spyOn(api, 'getThread').mockResolvedValue({ thrid: '7', subject: 'S', scope: 'mail', messages: [] } as never);
  const onclose = vi.fn();
  render(ThreadView, { thrid: '7', onclose });
  render(ConfirmDialog);
  const p = confirmDelete();
  await flush();
  await fireEvent.keyDown(document.body, { key: 'Escape' });
  expect(await p).toBe(false);
  expect(onclose).not.toHaveBeenCalled();
  await fireEvent.keyDown(document.body, { key: 'Escape' });
  expect(onclose).toHaveBeenCalledTimes(1);
});
