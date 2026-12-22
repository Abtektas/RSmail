import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api } from './api';
import { perform } from './actions';
import ConfirmDialog, { confirmDelete } from './ConfirmDialog.svelte';
import ThreadList from './ThreadList.svelte';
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

const thread = (n: number) => ({ thrid: `t${n}`, subject: `S${n}`, lastDate: 100 - n }) as never;

async function listWithDialog() {
  Element.prototype.scrollTo = vi.fn(); // jsdom lacks it; the virtualizer scrolls
  vi.spyOn(api, 'listThreads').mockResolvedValue([thread(0), thread(1)]);
  const onopen = vi.fn();
  render(ThreadList, { view: 'primary', counts: null, changed: 0, active: true, onview: vi.fn(), onopen });
  render(ConfirmDialog);
  await flush();
  await fireEvent.keyDown(document.body, { key: 'ArrowDown' }); // select row 0
  return onopen;
}

test('enter_on_cancel_does_not_open_thread_behind', async () => {
  const onopen = await listWithDialog();
  const p = confirmDelete();
  await flush();
  await fireEvent.keyDown(screen.getByText(strings.cancel), { key: 'Enter' });
  expect(await p).toBe(false);
  expect(onopen).not.toHaveBeenCalled();
});

test('enter_on_delete_does_not_open_thread_and_keeps_click', async () => {
  const onopen = await listWithDialog();
  const p = confirmDelete();
  await flush();
  const notPrevented = await fireEvent.keyDown(screen.getByText(strings.delete), { key: 'Enter' });
  expect(notPrevented).toBe(true); // native click on Delete still happens
  expect(onopen).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(strings.delete));
  expect(await p).toBe(true);
});

test('nav_keys_do_not_move_selection_behind_dialog', async () => {
  const onopen = await listWithDialog();
  const p = confirmDelete();
  await flush();
  await fireEvent.keyDown(document.body, { key: 'j' });
  await fireEvent.keyDown(document.body, { key: 'ArrowDown' });
  await fireEvent.click(screen.getByText(strings.cancel));
  await p;
  await fireEvent.keyDown(document.body, { key: 'Enter' });
  expect(onopen).toHaveBeenCalledTimes(1);
  expect(onopen.mock.calls[0][0].thrid).toBe('t0');
});

test('tab_stays_in_the_dialog', async () => {
  render(ConfirmDialog);
  const p = confirmDelete();
  await flush();
  const [cancel, del] = [screen.getByText(strings.cancel), screen.getByText(strings.delete)];
  const tab = (shiftKey = false) => fireEvent.keyDown(document.activeElement!, { key: 'Tab', shiftKey });
  expect(await tab()).toBe(false); // the browser does not move the focus itself
  expect(document.activeElement).toBe(del);
  await tab();
  expect(document.activeElement).toBe(cancel);
  await tab(true);
  expect(document.activeElement).toBe(del);
  await fireEvent.click(cancel);
  await p;
});
