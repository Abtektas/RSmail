import { render, screen } from '@testing-library/svelte';
import { get } from 'svelte/store';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { onEvent } = vi.hoisted(() => ({ onEvent: vi.fn() }));
vi.mock('./api', async (orig) => ({
  ...(await orig<typeof import('./api')>()),
  onEvent,
}));

import Banner from './Banner.svelte';
import { actionError } from './actions';
import { strings } from './strings';

type Failure = { kind: string; subject: string };
let emit: (p: Failure) => void = () => {};

beforeEach(() => {
  actionError.set(null);
  onEvent.mockImplementation((name: string, cb: (p: Failure) => void) => {
    if (name === 'op-failed') emit = cb;
    return Promise.resolve(() => {});
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.clearAllMocks();
});

test('op_failed_shows_text', async () => {
  render(Banner, { failures: true });
  emit({ kind: 'not_spam', subject: 'Hi' });
  await tick();
  expect(screen.getByRole('status').textContent).toBe(strings.actionFailed('not spam', 'Hi'));
});

test('newer_failure_replaces_and_resets_timer', async () => {
  vi.useFakeTimers();
  render(Banner, { failures: true });
  emit({ kind: 'archive', subject: 'A' });
  await tick();
  vi.advanceTimersByTime(4000);
  emit({ kind: 'trash', subject: 'B' });
  await tick();
  expect(screen.getByRole('status').textContent).toBe(strings.actionFailed('trash', 'B'));
  vi.advanceTimersByTime(4000); // 8 s: A's timer would have hidden it at 6 s
  await tick();
  expect(screen.getByRole('status').textContent).toBe(strings.actionFailed('trash', 'B'));
  vi.advanceTimersByTime(2500);
  await tick();
  expect(screen.queryByRole('status')).toBeNull();
});

test('action_error_store_shows', async () => {
  render(Banner, { failures: true });
  actionError.set({ text: strings.undoFailed });
  await tick();
  expect(screen.getByRole('status').textContent).toBe(strings.undoFailed);
  expect(get(actionError)).toBeNull();
});

// Node's process, without pulling in Node's types.
const node = (globalThis as unknown as { process: { on: Listen; off: Listen } }).process;
type Listen = (event: 'unhandledRejection', cb: (reason: unknown) => void) => void;

test('failed_listen_is_caught', async () => {
  const unhandled = vi.fn();
  node.on('unhandledRejection', unhandled);
  onEvent.mockImplementation(() => Promise.reject(new Error('no event bridge')));
  const { unmount } = render(Banner, { failures: true });
  unmount();
  await new Promise((r) => setTimeout(r, 10));
  node.off('unhandledRejection', unhandled);
  expect(unhandled).not.toHaveBeenCalled();
});
