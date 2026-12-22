import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { onEvent } = vi.hoisted(() => ({ onEvent: vi.fn() }));
vi.mock('./lib/api', async (orig) => ({
  ...(await orig<typeof import('./lib/api')>()),
  onEvent,
}));

import App from './App.svelte';
import { api, type Health, type SyncProblem } from './lib/api';
import { strings } from './lib/strings';

const health = (problem: SyncProblem | null): Health => ({
  lastSuccessAt: null,
  connected: false,
  warning: null,
  pendingBodies: 0,
  syncBusy: false,
  pendingOps: 0,
  failedOps: 0,
  problem,
});

const flush = async () => {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    await tick();
  }
};

let send: Record<string, (p: unknown) => void>;

beforeEach(() => {
  send = {};
  // jsdom has no scrollTo on elements.
  Element.prototype.scrollTo = () => {};
  onEvent.mockImplementation((name: string, cb: (p: unknown) => void) => {
    send[name] ??= cb;
    return Promise.resolve(() => {});
  });
  vi.spyOn(api, 'account').mockResolvedValue('u@example.com');
  vi.spyOn(api, 'unreadCounts').mockResolvedValue({ primary: 0, promotions: 0, spam: 0 });
  vi.spyOn(api, 'listThreads').mockResolvedValue([]);
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
});
afterEach(() => vi.restoreAllMocks());

test('signed_out_before_the_window_listened_shows_the_banner', async () => {
  const state = vi.spyOn(api, 'health').mockResolvedValue(health({ kind: 'signed_out' }));
  vi.spyOn(api, 'signIn').mockResolvedValue('u@example.com');
  render(App);
  await flush();
  expect(screen.getByText(strings.signedOut)).toBeTruthy();
  expect(screen.queryByText(strings.initialSync)).toBeNull();

  state.mockResolvedValue(health(null));
  await fireEvent.click(screen.getByText(strings.signInAgain));
  await flush();
  expect(screen.queryByText(strings.signedOut)).toBeNull();
});

test('keychain_error_is_shown_until_sync_works', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  render(App);
  await flush();
  expect(screen.getByText(strings.initialSync)).toBeTruthy();

  send['sync-status'](health({ kind: 'keychain', detail: 'locked' }));
  await flush();
  expect(screen.getByText(strings.keychainFailed('locked'))).toBeTruthy();
  expect(screen.queryByText(strings.initialSync)).toBeNull();

  send['sync-status'](health(null));
  await flush();
  expect(screen.queryByText(strings.keychainFailed('locked'))).toBeNull();
});

test('state_is_read_only_after_the_window_listens', async () => {
  const ready: (() => void)[] = [];
  onEvent.mockImplementation(() => new Promise((r) => ready.push(() => r(() => {}))));
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  render(App);
  await flush();
  expect(api.account).not.toHaveBeenCalled();
  ready.forEach((r) => r());
  await flush();
  expect(api.account).toHaveBeenCalled();
});
