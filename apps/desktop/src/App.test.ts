import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { onEvent } = vi.hoisted(() => ({ onEvent: vi.fn() }));
vi.mock('./lib/api', async (orig) => ({
  ...(await orig<typeof import('./lib/api')>()),
  onEvent,
}));

import App from './App.svelte';
import { accounts } from './lib/accounts';
import { api, showAccount, shownAccount, type Account, type Counts, type Health, type SyncProblem } from './lib/api';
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
  vi.spyOn(api, 'accounts').mockResolvedValue([{ number: 1, email: 'u@example.com', open: true }]);
  vi.spyOn(api, 'unreadCounts').mockResolvedValue({ primary: 0, promotions: 0, spam: 0 });
  vi.spyOn(api, 'listThreads').mockResolvedValue([]);
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
  vi.spyOn(api, 'threadOpen').mockResolvedValue();
  vi.spyOn(api, 'takeTarget').mockResolvedValue(null);
});
afterEach(() => {
  vi.restoreAllMocks();
  accounts.set([]);
  showAccount(1);
});

test('signed_out_before_the_window_listened_shows_the_banner', async () => {
  const state = vi.spyOn(api, 'health').mockResolvedValue(health({ kind: 'signed_out' }));
  vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com', open: true });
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
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: true, microsoft: null });
  const google = vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com', open: true });
  const signIn = vi.spyOn(api, 'signInAppPassword').mockResolvedValue({ number: 1, email: 'u@example.com', open: true });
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
  expect(signIn).toHaveBeenCalledWith(1, 'u@example.com', 'abcdefghijklmnop');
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
  expect(api.accounts).not.toHaveBeenCalled();
  ready.forEach((r) => r());
  await flush();
  expect(api.accounts).toHaveBeenCalled();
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

  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', account: 1, thrid: '7' });
  send['open-target'](null);
  await flush();
  expect(screen.getByText('Hello 7')).toBeTruthy();
  expect(api.threadOpen).toHaveBeenLastCalledWith('7');

  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'primary', account: 1 });
  send['open-target'](null);
  await flush();
  expect(screen.queryByText('Hello 7')).toBeNull();
  expect(api.threadOpen).toHaveBeenLastCalledWith(null);
});

test('a_click_that_launched_the_app_opens_its_thread', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => hello(id));
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', account: 1, thrid: '9' });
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
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', account: 1, thrid: '7' });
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
  vi.mocked(api.accounts).mockResolvedValue([]);
  vi.spyOn(api, 'signIn').mockResolvedValue({ number: 1, email: 'u@example.com', open: true });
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

const FIRST = { number: 1, email: 'u@example.com', open: true };
const SECOND = { number: 2, email: 'v@example.com', open: true };
const accountButton = (a: typeof FIRST) => screen.queryByRole('button', { name: strings.accounts.show(a.email) });
/** The account that each call of a command without an id would go to. */
const asked = () => {
  const of: number[] = [];
  vi.mocked(api.listThreads).mockImplementation(async () => (of.push(shownAccount()), []));
  return of;
};

test('one_account_shows_no_list_of_accounts', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, { ...SECOND, open: false }]);
  render(App);
  await flush();
  expect(accountButton(FIRST)).toBeNull();
  expect(screen.queryByRole('button', { name: strings.accounts.add })).toBeNull();
});

test('switching_shows_the_inbox_of_the_other_account', async () => {
  vi.spyOn(api, 'health').mockImplementation(async () => health(shownAccount() === 2 ? { kind: 'signed_out' } : null));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND]);
  const of = asked();
  render(App);
  await flush();
  expect(accountButton(FIRST)!.getAttribute('aria-pressed')).toBe('true');
  await fireEvent.click(screen.getByRole('button', { name: strings.views.sent }));
  await flush();
  expect(of).toEqual([1, 1]);

  await fireEvent.click(accountButton(SECOND)!);
  await flush();
  expect(of).toEqual([1, 1, 2]);
  expect(accountButton(SECOND)!.getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('tab', { name: strings.views.primary })).toBeTruthy();
  expect(screen.getByText(strings.signedOut)).toBeTruthy();

  // Mail of the account that does not show is no reason to read the list again.
  send['threads-changed']({ account: 1, ids: [] });
  await flush();
  expect(of).toEqual([1, 1, 2]);
  send['threads-changed']({ account: 2, ids: [] });
  await flush();
  expect(of).toEqual([1, 1, 2, 2]);
});

test('an_answer_for_the_account_before_the_switch_is_dropped', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND]);
  let late = (_: Counts) => {};
  vi.mocked(api.unreadCounts).mockReturnValueOnce(new Promise((ok) => (late = ok)));
  render(App);
  await flush();
  vi.mocked(api.unreadCounts).mockResolvedValue({ primary: 2, promotions: 0, spam: 0 });
  await fireEvent.click(accountButton(SECOND)!);
  await flush();
  late({ primary: 71, promotions: 0, spam: 0 });
  await flush();
  expect(screen.getByRole('button', { name: `${strings.views.inbox}, 2` })).toBeTruthy();
});

test('a_notification_of_the_other_account_switches_to_it', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => hello(id));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND]);
  render(App);
  await flush();
  vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind: 'thread', account: 2, thrid: '2-7' });
  send['open-target'](null);
  await flush();
  expect(screen.getByText('Hello 2-7')).toBeTruthy();
  expect([shownAccount(), accountButton(SECOND)!.getAttribute('aria-pressed')]).toEqual([2, 'true']);

  // About many mails, or not about a mail.
  for (const [kind, account] of [['primary', 1], ['account', 2]] as const) {
    vi.mocked(api.takeTarget).mockResolvedValueOnce({ kind, account });
    send['open-target'](null);
    await flush();
    expect(shownAccount()).toBe(account);
    expect(screen.queryByText('Hello 2-7')).toBeNull();
  }
});

test('an_added_account_is_shown_unless_the_user_left_the_sign_in', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: false, appPassword: false, microsoft: null });
  const third = { number: 3, email: 'w@example.com', open: true };
  let answer = (_: Account) => {};
  const signIn = vi.spyOn(api, 'signInAppPassword').mockImplementation(() => new Promise((ok) => (answer = ok)));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND]);
  render(App);
  await flush();
  const add = async (a: Account) => {
    await fireEvent.click(screen.getByRole('button', { name: strings.accounts.add }));
    await flush();
    await fireEvent.input(screen.getByLabelText(strings.appPassword.email), { target: { value: a.email } });
    await fireEvent.input(screen.getByLabelText(strings.appPassword.password), { target: { value: 'abcdefghijklmnop' } });
    await fireEvent.click(screen.getByText(strings.appPassword.submit));
    await flush();
    expect(signIn).toHaveBeenLastCalledWith(null, a.email, 'abcdefghijklmnop');
  };
  await add(third);
  await fireEvent.click(screen.getByText(strings.cancel));
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND, third]);
  answer(third);
  await flush();
  expect(screen.getByText(strings.accounts.added(third.email))).toBeTruthy();
  expect(accountButton(third)!.getAttribute('aria-pressed')).toBe('false');
  expect(shownAccount()).toBe(1);

  await add(third);
  answer(third);
  await flush();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(shownAccount()).toBe(3);
});

test('after_a_removal_another_account_or_the_sign_in_shows', async () => {
  vi.spyOn(api, 'health').mockResolvedValue(health(null));
  vi.spyOn(api, 'signInWays').mockResolvedValue({ google: true, appPassword: false, microsoft: null });
  vi.mocked(api.accounts).mockResolvedValue([FIRST, SECOND]);
  render(App);
  await flush();
  accounts.set([SECOND]);
  await flush();
  expect(shownAccount()).toBe(2);
  accounts.set([]);
  await flush();
  expect(screen.getByText(strings.signInButton)).toBeTruthy();
});
