import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

vi.mock('./lib/api', async (orig) => ({
  ...(await orig<typeof import('./lib/api')>()),
  onEvent: vi.fn(() => Promise.resolve(() => {})),
}));

import App from './App.svelte';
import { api, onEvent, type Appearance, type Thread } from './lib/api';
import { appearance } from './lib/appearance';
import { defaults } from './lib/settings/testSettings';
import { strings } from './lib/strings';

const look: Appearance = { theme: 'system', density: 'comfortable', textSize: 'normal', mailWidth: 'comfortable' };
const now = Math.floor(Date.now() / 1000);
const mail = (i: number): Thread => ({
  thrid: String(i),
  subject: `Subject ${i}`,
  snippet: '',
  participants: [{ name: `Sender ${i}`, address: `s${i}@example.com`, raw: '' }],
  lastDate: now - i * 60,
  messageCount: 1,
  unread: false,
  hasAttachments: false,
  starred: false,
});

const withMessage = (id: string) => ({
  thrid: id,
  subject: `Opened ${id}`,
  scope: 'mail' as const,
  messages: [
    { msgid: `m${id}`, from: { name: 'Writer', address: 'w@example.com', raw: '' }, to: [], cc: [], date: now, snippet: null, hasAttachments: false, unread: false, starred: false, draft: false },
  ],
});

/** Opens mail 1 with a reply under it. */
async function replyToFirst() {
  vi.mocked(api.getThread).mockImplementation(async (id) => withMessage(id));
  vi.spyOn(api, 'loadBody').mockResolvedValue({ remoteCount: 1, spam: false, attachments: [], summaryRoom: null, security: null });
  vi.spyOn(api, 'newReply').mockRejectedValue('offline');
  await fireEvent.click(row(1));
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: /^Reply to/ }));
  await flush();
  expect(screen.getByText('offline')).toBeTruthy();
}

const flush = async () => {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    await tick();
  }
};
const later = async (ms: number) => {
  await vi.advanceTimersByTimeAsync(ms);
  await flush();
};
const row = (i: number) => screen.getByText(`Sender ${i}`).closest<HTMLButtonElement>('button.open')!;
const title = () => screen.queryByRole('heading', { name: /^Opened/ })?.textContent;
const setWidth = (px: number) => Object.defineProperty(window, 'innerWidth', { value: px, configurable: true, writable: true });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  setWidth(1280);
  appearance.set(look);
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  // jsdom lays nothing out, and the list shows only rows that fit its height.
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(600);
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(340);
  vi.spyOn(api, 'accounts').mockResolvedValue([{ number: 1, email: 'u@example.com', open: true }]);
  vi.spyOn(api, 'settings').mockResolvedValue([{ ...defaults, appearance: look }, { login: false, loginPossible: false, language: 'en', version: '0.1.0', updates: true }]);
  vi.spyOn(api, 'health').mockResolvedValue({
    lastSuccessAt: null,
    connected: true,
    warning: null,
    pendingBodies: 0,
    syncBusy: false,
    pendingOps: 0,
    failedOps: 0,
    problem: null,
  });
  vi.spyOn(api, 'unreadCounts').mockResolvedValue({ primary: 0, promotions: 0, spam: 0 });
  vi.spyOn(api, 'listThreads').mockResolvedValue([1, 2, 3, 4].map(mail));
  vi.spyOn(api, 'getThread').mockImplementation(async (id) => ({ thrid: id, subject: `Opened ${id}`, scope: 'mail', messages: [] }));
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
  vi.spyOn(api, 'threadOpen').mockResolvedValue();
  vi.spyOn(api, 'takeTarget').mockResolvedValue(null);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test('arrow_keys_open_only_the_mail_they_stop_at', async () => {
  render(App);
  await flush();
  for (let i = 0; i < 3; i++) await fireEvent.keyDown(window, { key: 'ArrowDown' });
  expect(api.getThread).not.toHaveBeenCalled();
  await later(200);
  expect(vi.mocked(api.getThread).mock.calls).toEqual([['3']]);
  expect(title()).toBe('Opened 3');
  expect(row(3).getAttribute('aria-current')).toBe('true');
});

test('enter_on_another_button_does_not_open_a_mail', async () => {
  render(App);
  await flush();
  await fireEvent.click(row(1));
  await flush();
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await fireEvent.keyDown(screen.getByRole('button', { name: strings.views.sent }), { key: 'Enter' });
  await flush();
  expect(title()).toBe('Opened 1');
  row(1).focus();
  await fireEvent.keyDown(row(1), { key: 'ArrowDown' });
  await flush();
  expect(document.activeElement).toBe(row(3));
  await fireEvent.keyDown(row(3), { key: 'ArrowUp' });
  await fireEvent.keyDown(row(2), { key: 'Enter' });
  await flush();
  expect(title()).toBe('Opened 2');
});

test('stars_in_the_list_and_the_starred_view', async () => {
  const act = vi.spyOn(api, 'act').mockResolvedValue(['5']);
  const undo = vi.spyOn(api, 'undo').mockResolvedValue();
  render(App);
  await flush();
  const inRow = (i: number, name: string) => within(row(i).closest<HTMLElement>('.row')!).queryByRole('button', { name, hidden: true })!;
  const { star, unstar } = strings.actionTips;
  await fireEvent.click(inRow(2, star));
  await flush();
  expect(act).toHaveBeenLastCalledWith('2', 'mail', 'star');
  expect(within(row(2)).getByRole('img', { name: strings.starred })).toBeTruthy();
  await fireEvent.click(inRow(2, unstar));
  await flush();
  expect(within(row(2)).queryByRole('img', { name: strings.starred })).toBeNull();

  vi.mocked(api.listThreads).mockResolvedValue([1, 2].map((i) => ({ ...mail(i), starred: true })));
  await fireEvent.click(screen.getByRole('button', { name: strings.views.starred }));
  await flush();
  expect(api.listThreads).toHaveBeenLastCalledWith('starred', null, 100, null);
  await fireEvent.click(inRow(1, unstar));
  await flush();
  expect(screen.queryByText('Sender 1')).toBeNull();
  expect(row(2)).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: strings.undo }));
  expect(undo).toHaveBeenLastCalledWith(['5']);
});

test('the_unread_filter_keeps_what_is_read_until_it_is_off', async () => {
  const act = vi.spyOn(api, 'act').mockResolvedValue(['5']);
  render(App);
  await flush();
  const heading = () => screen.getByRole('heading', { level: 1, name: /^(Inbox|Unread|Sent)$/ }).textContent;
  const filter = () => screen.getByRole('button', { name: strings.onlyUnread });
  vi.mocked(api.listThreads).mockResolvedValue([1, 2, 3].map((i) => ({ ...mail(i), unread: true })));
  await fireEvent.click(filter());
  await flush();
  expect(api.listThreads).toHaveBeenLastCalledWith('primary', null, 100, []);
  expect([filter().getAttribute('aria-pressed'), heading()]).toEqual(['true', strings.unread]);

  await fireEvent.click(row(2));
  await flush();
  const name = strings.actionTips.mark_read;
  await fireEvent.click(within(row(3).closest<HTMLElement>('.row')!).getByRole('button', { name, hidden: true }));
  await flush();
  expect(act).toHaveBeenLastCalledWith('3', 'mail', 'mark_read');
  const [, changed] = vi.mocked(onEvent).mock.calls.filter((c) => c[0] === 'threads-changed').at(-1)!;
  changed({ account: 1 });
  await later(1000);
  expect(api.listThreads).toHaveBeenLastCalledWith('primary', null, 100, ['2', '3']);

  // Off with another folder, and what was kept is forgotten.
  await fireEvent.click(screen.getByRole('button', { name: strings.views.sent }));
  await flush();
  expect(api.listThreads).toHaveBeenLastCalledWith('sent', null, 100, null);
  expect(heading()).toBe(strings.views.sent);
  vi.mocked(api.listThreads).mockResolvedValue([]);
  await fireEvent.click(screen.getByRole('button', { name: strings.views.inbox }));
  await flush();
  expect(filter().getAttribute('aria-pressed')).toBe('false');
  expect(screen.getByText(strings.emptyView)).toBeTruthy();
  await fireEvent.click(filter());
  await flush();
  expect(api.listThreads).toHaveBeenLastCalledWith('primary', null, 100, []);
  expect(screen.getByText(strings.noUnread)).toBeTruthy();
});

test('a_narrow_window_covers_the_list_and_search_uncovers_it', async () => {
  setWidth(800);
  render(App);
  await flush();
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await later(200);
  expect(title()).toBeUndefined();
  await fireEvent.keyDown(window, { key: 'Enter' });
  await flush();
  expect(title()).toBe('Opened 1');
  expect(screen.getByRole('button', { name: strings.back })).toBeTruthy();

  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.back }));
  await flush();
  expect(screen.queryByRole('heading', { name: strings.settings })).toBeNull();
  await fireEvent.click(row(1));
  await flush();

  const field = screen.getByRole('textbox', { name: strings.searchPlaceholder });
  const column = field.closest('section')!;
  const reading = document.querySelector('.reading')!;
  expect(column.classList).toContain('covered');
  await fireEvent.keyDown(window, { key: 'k', metaKey: true });
  await flush();
  expect(column.classList).not.toContain('covered');
  expect(reading.classList).toContain('covered');
  expect(document.activeElement).toBe(field);

  // Escape goes back to the mail, which was only out of sight.
  await fireEvent.keyDown(field, { key: 'Escape' });
  await flush();
  expect(column.classList).toContain('covered');
  expect(reading.classList).not.toContain('covered');
  expect(title()).toBe('Opened 1');

  // A row, also the one of the hidden mail, shows its mail again.
  await fireEvent.keyDown(window, { key: 'k', metaKey: true });
  await flush();
  await fireEvent.click(row(1));
  await flush();
  expect(column.classList).toContain('covered');
});

test('settings_open_with_the_shortcut_and_give_way_to_a_mail', async () => {
  const mac = { login: false, loginPossible: false, language: 'en', version: '0.1.0', updates: true };
  let saved = { ...defaults, appearance: look };
  vi.mocked(api.settings).mockImplementation(async () => [saved, mac]);
  const save = vi.spyOn(api, 'changeSettings').mockImplementation(async (change) => {
    saved = { ...saved, ...change };
  });
  render(App);
  await flush();
  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await flush();
  expect(screen.getByRole('heading', { name: strings.settings })).toBeTruthy();

  const compact = screen.getByRole('button', { name: strings.look.densities.compact });
  await fireEvent.click(compact);
  await flush();
  expect(compact.getAttribute('aria-pressed')).toBe('true');
  expect(save).toHaveBeenCalledWith({ appearance: { ...look, density: 'compact' } });
  expect(row(1).closest('.row')!.classList).toContain('compact');

  save.mockRejectedValueOnce('disk full');
  await fireEvent.click(screen.getByRole('button', { name: strings.look.themes.dark }));
  await flush();
  expect(screen.getByRole('alert').textContent).toBe('disk full');

  await fireEvent.click(row(2));
  await flush();
  expect(screen.queryByRole('heading', { name: strings.settings })).toBeNull();
  expect(title()).toBe('Opened 2');
});

test('arrow_keys_leave_a_reply_and_a_page_alone', async () => {
  render(App);
  await flush();
  await replyToFirst();
  await fireEvent.keyDown(document.body, { key: 'ArrowDown' });
  await later(200);
  expect(title()).toBe('Opened 1');
  expect(screen.getByText('offline')).toBeTruthy();

  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await flush();
  await fireEvent.keyDown(document.body, { key: 'ArrowDown' });
  await later(200);
  expect(screen.getByRole('heading', { name: strings.settings })).toBeTruthy();

  // Without a reply they move on, but not from a button of the reading pane.
  await fireEvent.click(row(2));
  await flush();
  await fireEvent.keyDown(screen.getByRole('button', { name: strings.plainText }), { key: 'ArrowDown' });
  await later(200);
  expect(title()).toBe('Opened 2');
  await fireEvent.keyDown(document.body, { key: 'ArrowDown' });
  await later(200);
  expect(title()).toBe('Opened 3');
});

test('a_later_choice_cancels_the_pending_mail', async () => {
  render(App);
  await flush();
  await fireEvent.click(row(1));
  await flush();
  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await fireEvent.keyDown(window, { key: 'Escape' });
  await later(200);
  expect(title()).toBeUndefined();

  await fireEvent.keyDown(window, { key: 'ArrowDown' });
  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await later(200);
  expect(screen.getByRole('heading', { name: strings.settings })).toBeTruthy();
});

test('an_action_on_the_row_of_the_open_mail_closes_it', async () => {
  vi.spyOn(api, 'act').mockResolvedValue(['1']);
  render(App);
  await flush();
  await fireEvent.click(row(1));
  await flush();
  const trash = (i: number) =>
    row(i).parentElement!.querySelector<HTMLButtonElement>(`[title="${strings.actionTips.trash}"]`)!;
  await fireEvent.click(trash(3));
  await flush();
  expect(title()).toBe('Opened 1');
  await fireEvent.click(trash(1));
  await flush();
  expect(title()).toBeUndefined();
});

test('images_shown_once_are_blocked_again_on_return', async () => {
  vi.mocked(api.getThread).mockImplementation(async (id) => withMessage(id));
  vi.spyOn(api, 'loadBody').mockResolvedValue({ remoteCount: 1, spam: false, attachments: [], summaryRoom: null, security: null });
  render(App);
  await flush();
  await fireEvent.click(row(1));
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.showImages }));
  await flush();
  expect(screen.queryByRole('button', { name: strings.showImages })).toBeNull();
  await fireEvent.click(row(2));
  await flush();
  await fireEvent.click(row(1));
  await flush();
  expect(screen.getByRole('button', { name: strings.showImages })).toBeTruthy();
});

test('clicking_the_open_mail_marks_it_read_again', async () => {
  const read = vi.spyOn(api, 'markRead').mockResolvedValue();
  render(App);
  await flush();
  await fireEvent.click(row(1));
  await flush();
  expect(read).not.toHaveBeenCalled();
  await fireEvent.click(row(1));
  await flush();
  expect(read).toHaveBeenCalledWith('1');
  expect(api.getThread).toHaveBeenCalledTimes(1);
});

test('a_covered_page_or_hit_comes_back_after_the_search_shortcut', async () => {
  setWidth(800);
  vi.spyOn(api, 'searchLocal').mockResolvedValue([
    { thrid: '4', msgid: 'm4', from: mail(4).participants[0], date: now, subject: [{ text: 'Found', hit: true }], snippet: [], hasAttachments: false },
  ]);
  vi.spyOn(api, 'searchServer').mockResolvedValue([]);
  render(App);
  await flush();
  const reading = () => document.querySelector('.reading')!;
  const field = screen.getByRole('textbox', { name: strings.searchPlaceholder });
  const summon = async () => {
    await fireEvent.keyDown(window, { key: 'k', metaKey: true });
    await flush();
  };

  // Asking again for the page that is out of sight shows it.
  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await flush();
  await summon();
  expect(reading().classList).toContain('covered');
  await fireEvent.keyDown(window, { key: ',', metaKey: true });
  await flush();
  expect(reading().classList).not.toContain('covered');

  // Escape returns to a mail opened from the results, not to the plain list.
  await summon();
  await fireEvent.input(field, { target: { value: 'found' } });
  await fireEvent.submit(field.closest('form')!);
  await flush();
  await fireEvent.click(document.querySelector('#hit-0')!);
  await flush();
  expect(title()).toBe('Opened 4');
  await summon();
  await fireEvent.keyDown(field, { key: 'Escape' });
  await flush();
  expect(title()).toBe('Opened 4');
  expect(reading().classList).not.toContain('covered');

  // A wider window shows both, and Escape closes the mail at once.
  await summon();
  setWidth(1280);
  await fireEvent(window, new Event('resize'));
  await flush();
  await fireEvent.keyDown(document.body, { key: 'Escape' });
  await flush();
  expect(title()).toBeUndefined();
});
