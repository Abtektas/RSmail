import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const events = vi.hoisted((): Record<string, (p: unknown) => void> => ({}));

vi.mock('./lib/api', async (orig) => ({
  ...(await orig<typeof import('./lib/api')>()),
  onEvent: vi.fn((name: string, f: (p: unknown) => void) => {
    events[name] = f;
    return Promise.resolve(() => {});
  }),
}));

import App from './App.svelte';
import { api } from './lib/api';
import { strings } from './lib/strings';

const text = strings.commands;
const flush = async () => {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    await tick();
  }
};
const press = (key: string) => fireEvent.keyDown(document.activeElement ?? document.body, { key });
/** What the menu bar sends: an own command, or `null` for the list. */
const menu = async (id: string | null) => {
  events['menu-command'](id);
  await tick();
};

beforeEach(async () => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    this.open = false;
    this.dispatchEvent(new Event('close'));
  };
  Element.prototype.scrollTo = () => {};
  Element.prototype.scrollIntoView = () => {};
  vi.spyOn(api, 'accounts').mockResolvedValue([{ number: 1, email: 'u@example.com', open: true }]);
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
  vi.spyOn(api, 'listThreads').mockResolvedValue([]);
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
  vi.spyOn(api, 'threadOpen').mockResolvedValue();
  vi.spyOn(api, 'markRead').mockResolvedValue();
  vi.spyOn(api, 'loadBody').mockResolvedValue({ remoteCount: 0, spam: false, attachments: [], summaryRoom: null, security: null });
  vi.spyOn(api, 'summary').mockResolvedValue({ kind: 'none' });
  vi.spyOn(api, 'translationOffer').mockResolvedValue(null);
  vi.spyOn(api, 'userCommands').mockResolvedValue([[{ id: 'count', title: 'Count words', key: 'cmd+shift+u' }], []]);
  vi.spyOn(api, 'userTheme').mockResolvedValue({ light: [], dark: [], sizes: [] });
  const from = { name: 'Ann', address: 'ann@x.no', raw: '' };
  const m = { from, to: [], cc: [], date: 1, snippet: null, hasAttachments: false, unread: false, starred: false };
  vi.spyOn(api, 'getThread').mockResolvedValue({
    thrid: '7',
    subject: 'S',
    scope: 'mail',
    messages: [
      { ...m, msgid: '1', draft: false },
      { ...m, msgid: '2', draft: true },
    ],
  });
});
afterEach(() => vi.restoreAllMocks());

const open = async (target: Awaited<ReturnType<typeof api.takeTarget>>) => {
  vi.spyOn(api, 'takeTarget').mockResolvedValue(target);
  render(App);
  await flush();
};

test('the_list_finds_a_command_and_runs_it_on_the_open_mail', async () => {
  await open({ kind: 'thread', account: 1, thrid: '7' });
  const run = vi.spyOn(api, 'runUserCommand').mockResolvedValue({ ok: true, text: '<b>42</b>', errorText: '' });
  await menu(null);
  const behind = vi.fn();
  window.addEventListener('keydown', behind);
  await fireEvent.input(screen.getByRole('combobox'), { target: { value: 'words count' } });
  expect(screen.getAllByRole('option')).toHaveLength(1);
  await press('Enter');
  window.removeEventListener('keydown', behind);
  await flush();
  expect(behind).not.toHaveBeenCalled();
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(run).toHaveBeenCalledExactlyOnceWith('1', 'count');
  // Text, never markup.
  expect(screen.getByText('<b>42</b>').tagName).toBe('PRE');
  await press('Escape');
  await flush();
  expect(screen.queryByText('<b>42</b>')).toBeNull();
  expect(screen.getByRole('heading', { name: 'S' })).toBeTruthy();
});

test('the_list_stars_the_open_mail_not_the_draft_under_it', async () => {
  await open({ kind: 'thread', account: 1, thrid: '7' });
  const star = vi.spyOn(api, 'star').mockResolvedValue();
  await menu(null);
  await fireEvent.click(screen.getByRole('option', { name: new RegExp(`^${strings.actionTips.star}\\b`) }));
  await flush();
  expect(star).toHaveBeenCalledExactlyOnceWith('1', true);
  await menu(null);
  expect(screen.getByRole('option', { name: new RegExp(`^${strings.actionTips.unstar}\\b`) })).toBeTruthy();
});

test('without_an_open_mail_nothing_runs_on_one', async () => {
  await open(null);
  const run = vi.spyOn(api, 'runUserCommand').mockResolvedValue(null);
  await menu('count');
  expect(screen.getByText(text.noMail)).toBeTruthy();
  await menu(null);
  expect(run).not.toHaveBeenCalled();
  const titles = screen.getAllByRole('option').map((o) => o.querySelector('span')!.textContent);
  expect(titles).toContain(strings.settings);
  expect(titles).not.toContain('Count words');
  expect(titles).not.toContain(strings.reply);
});

test('a_key_runs_a_command_that_can_be_cancelled_or_refused', async () => {
  await open({ kind: 'thread', account: 1, thrid: '7' });
  let fail = (_: string) => {};
  const run = vi.spyOn(api, 'runUserCommand').mockReturnValue(new Promise((_, no) => (fail = no)));
  const cancel = vi.spyOn(api, 'cancelUserCommand').mockResolvedValue();
  const key = () => menu('count');
  await key();
  await flush();
  expect(screen.getByText(text.running)).toBeTruthy();
  await menu(null); // not over a dialog
  expect(screen.queryByRole('combobox')).toBeNull();
  await press('Escape');
  expect(cancel).toHaveBeenCalledTimes(1);
  fail('cancelled');
  await flush();
  expect(screen.queryByText(text.running)).toBeNull();

  run.mockResolvedValue(null); // the user said no
  await key();
  await flush();
  expect(screen.queryByText('Count words')).toBeNull();

  run.mockRejectedValue('the program is missing');
  await key();
  await flush();
  expect(screen.getByText(text.failed('the program is missing'))).toBeTruthy();
  await press('Escape');
});

test('another_mail_closes_the_list', async () => {
  await open({ kind: 'thread', account: 1, thrid: '7' });
  await menu(null);
  expect(screen.getByRole('combobox')).toBeTruthy();
  vi.spyOn(api, 'takeTarget').mockResolvedValue({ kind: 'thread', account: 1, thrid: '8' });
  events['open-target'](null);
  await flush();
  expect(screen.queryByRole('combobox')).toBeNull();
});
