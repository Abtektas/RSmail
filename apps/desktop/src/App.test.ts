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
import { panels } from './lib/composeStore';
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
  // jsdom has no showModal.
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
    this.dispatchEvent(new Event('close'));
  };
  // jsdom has no scrollTo on elements.
  Element.prototype.scrollTo = () => {};
  onEvent.mockImplementation((name: string, cb: (p: unknown) => void) => {
    send[name] ??= cb;
    return Promise.resolve(() => {});
  });
  vi.spyOn(api, 'account').mockResolvedValue({ number: 1, email: 'u@example.com' });
  vi.spyOn(api, 'unreadCounts').mockResolvedValue({ primary: 0, promotions: 0, spam: 0 });
  vi.spyOn(api, 'listThreads').mockResolvedValue([]);
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
  vi.spyOn(api, 'threadOpen').mockResolvedValue();
  vi.spyOn(api, 'takeTarget').mockResolvedValue(null);
});
afterEach(() => vi.restoreAllMocks());

test('signed_out_before_the_window_listened_shows_the_banner', async () => {
  const state = vi.spyOn(api, 'health').mockResolvedValue(health({ kind: 'signed_out' }));
  vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com' });
  render(App);
  await flush();
  expect(screen.getByText(strings.signedOut)).toBeTruthy();
  expect(screen.queryByText(strings.initialSync)).toBeNull();

  await fireEvent.click(screen.getByText(strings.signInAgain));
  await flush();
  await fireEvent.click(screen.getByText(strings.cancel));
  await flush();
  expect(screen.queryByRole('dialog')).toBeNull();
  await fireEvent.click(screen.getByText(strings.signInAgain));
  await flush();
  state.mockResolvedValue(health(null));
  await fireEvent.click(screen.getByText(strings.signInButton));
  await flush();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByText(strings.signedOut)).toBeNull();
});

test('a_refused_app_password_is_asked_for_again_over_the_window', async () => {
  const state = vi.spyOn(api, 'health').mockResolvedValue(health({ kind: 'signed_out' }));
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: true });
  const google = vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com' });
  const signIn = vi.spyOn(api, 'signInAppPassword').mockResolvedValue({ number: 1, email: 'u@example.com' });
  render(App);
  await flush();
  await fireEvent.click(screen.getByText(strings.signInAgain));
  await flush();
  expect(google).not.toHaveBeenCalled();
  expect(screen.queryByLabelText(strings.appPassword.email)).toBeNull();
  const field = screen.getByLabelText(strings.appPassword.password);
  const behind = vi.fn();
  window.addEventListener('keydown', behind);
  await fireEvent.keyDown(field, { key: 'e' });
  // The focus can be on nothing, for example after a click beside the fields.
  await fireEvent.keyDown(document.body, { key: 'j' });
  window.removeEventListener('keydown', behind);
  expect(behind).not.toHaveBeenCalled();

  state.mockResolvedValue(health(null));
  await fireEvent.input(field, { target: { value: 'abcdefghijklmnop' } });
  await fireEvent.click(screen.getByText(strings.appPassword.submit));
  await flush();
  expect(signIn).toHaveBeenCalledWith('u@example.com', 'abcdefghijklmnop');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByText(strings.signedOut)).toBeNull();
});

test('keychain_error_is_shown_until_sync_works', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  render(App);
  await flush();
  expect(screen.getByText(strings.initialSync)).toBeTruthy();

  send['sync-status']({ account: 2, ...health({ kind: 'keychain', detail: 'other' }) });
  await flush();
  expect(screen.queryByText(strings.keychainFailed('other'))).toBeNull();

  send['sync-status']({ account: 1, ...health({ kind: 'keychain', detail: 'locked' }) });
  await flush();
  expect(screen.getByText(strings.keychainFailed('locked'))).toBeTruthy();
  expect(screen.queryByText(strings.initialSync)).toBeNull();

  send['sync-status']({ account: 1, ...health(null) });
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

const hello = (thrid: string) => ({ thrid, subject: `Hello ${thrid}`, scope: 'mail' as const, messages: [] });

test('a_clicked_notification_leaves_drafts_and_opens_its_thread', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => hello(id));
  render(App);
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: new RegExp(strings.drafts) }));
  await flush();
  expect(screen.queryByRole('tab', { name: new RegExp(strings.views.primary) })).toBeNull();

  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', thrid: '7' });
  send['open-target'](null);
  await flush();
  expect(screen.getByText('Hello 7')).toBeTruthy();
  expect(api.threadOpen).toHaveBeenLastCalledWith('7');

  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'primary' });
  send['open-target'](null);
  await flush();
  expect(screen.queryByText('Hello 7')).toBeNull();
  expect(api.threadOpen).toHaveBeenLastCalledWith(null);
});

test('a_click_that_launched_the_app_opens_its_thread', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => hello(id));
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', thrid: '9' });
  render(App);
  await flush();
  expect(screen.getByText('Hello 9')).toBeTruthy();
});

test('diagnostics_opens_from_the_tray_and_from_the_sync_line', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => hello(id));
  vi.spyOn(api, 'diagnostics').mockResolvedValue({
    health: health(null),
    history: [],
    actions: [],
    notifications: 'allowed',
    version: '1.2.3',
  });
  const shown = () => screen.queryByRole('heading', { name: strings.diagnostics });
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', thrid: '7' });
  render(App);
  await flush();
  expect(screen.getByText('Hello 7')).toBeTruthy();
  expect(shown()).toBeNull();

  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'diagnostics' });
  send['open-target'](null);
  await flush();
  expect(shown()).toBeTruthy();
  expect(screen.queryByText('Hello 7')).toBeNull();

  await fireEvent.click(screen.getByText(strings.views.sent));
  await flush();
  expect(shown()).toBeNull();

  await fireEvent.click(screen.getByTitle(new RegExp(`^${strings.diagnostics}`)));
  await flush();
  expect(shown()).toBeTruthy();
});

test('diagnostics_asked_for_before_the_sign_in_opens_after_it', async () => {
  vi.mocked(api.account).mockResolvedValue(null);
  vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com' });
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'diagnostics').mockRejectedValue('not now');
  render(App);
  await flush();
  send['open-target'](null);
  await flush();
  expect(api.takeTarget).not.toHaveBeenCalled();
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'diagnostics' });
  await fireEvent.click(screen.getByText(strings.signInButton));
  await flush();
  expect(screen.getByRole('heading', { name: strings.diagnostics })).toBeTruthy();
});

test('before_a_quit_the_window_saves_and_then_answers', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  const ready = vi.spyOn(api, 'quitReady').mockResolvedValue();
  let saved: () => void = () => {};
  const panel = {
    id: () => null,
    focus: () => {},
    focused: () => false,
    save: () => new Promise<void>((done) => (saved = done)),
    discard: async () => {},
  };
  render(App);
  await flush();
  panels.add(panel);
  send['save-now'](null);
  await flush();
  expect(ready).not.toHaveBeenCalled();
  saved();
  await flush();
  panels.delete(panel);
  expect(ready).toHaveBeenCalledOnce();
});
