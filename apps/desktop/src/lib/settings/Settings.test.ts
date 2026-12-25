import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const events = vi.hoisted((): Record<string, (p?: unknown) => void> => ({}));
vi.mock('../api', async (orig) => ({
  ...(await orig<typeof import('../api')>()),
  onEvent: vi.fn(async (name: string, f: () => void) => {
    events[name] = f;
    return () => {};
  }),
}));

import { api, type Health, type Mac, type Settings as Data } from '../api';
import { get } from 'svelte/store';
import { accounts, signingIn } from '../accounts';
import { emptyDraft } from '../compose';
import { composer, openComposer } from '../composeStore';
import ConfirmDialog from '../ConfirmDialog.svelte';
import { strings } from '../strings';
import { newVersion, updating } from '../updates';
import Settings from './Settings.svelte';
import { defaults } from './testSettings';

const text = strings.prefs;
let saved: Data;
const healthy: Health = {
  lastSuccessAt: 1,
  connected: true,
  warning: null,
  pendingBodies: 0,
  syncBusy: false,
  pendingOps: 0,
  failedOps: 0,
  problem: null,
};

const flush = async () => {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    await tick();
  }
};

beforeEach(() => {
  saved = structuredClone(defaults);
  accounts.set([{ number: 1, email: 'u@example.com', open: true }]);
  vi.spyOn(api, 'health').mockResolvedValue(healthy);
  vi.spyOn(api, 'settings').mockImplementation(async () => [saved, { login: false, loginPossible: true, language: 'tr', version: '0.1.0', updates: true }]);
  vi.spyOn(api, 'changeSettings').mockImplementation(async (change) => {
    saved = { ...saved, ...change };
  });
  vi.spyOn(api, 'notificationPermission').mockResolvedValue('allowed');
  vi.spyOn(api, 'allowedSenders').mockResolvedValue([]);
  vi.spyOn(api, 'summaryModel').mockResolvedValue('ready');
  vi.spyOn(api, 'installedLanguages').mockResolvedValue(['en', 'nb']);
  vi.spyOn(api, 'userCommands').mockResolvedValue([[], []]);
  vi.spyOn(api, 'userTheme').mockResolvedValue({ light: [], dark: [], sizes: [] });
  vi.spyOn(api, 'storage').mockResolvedValue({
    messages: 1234,
    mailBytes: 3 * 1024 ** 3,
    imageBytes: 2048,
    summaries: 1,
    translations: 0,
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  accounts.set([]);
  composer.set(null);
});

async function open(page: keyof typeof text.pages) {
  render(Settings, { email: 'u@example.com' });
  await flush();
  await fireEvent.click(screen.getByRole('tab', { name: text.pages[page] }));
  await flush();
}
/** Picks `option` of the setting called `name`. */
async function pick(name: string, option: string) {
  const group = screen.getByRole('group', { name });
  const button = [...group.querySelectorAll('button')].find((b) => b.textContent === option)!;
  await fireEvent.click(button);
  await flush();
  return button;
}
const flip = async (name: string) => {
  await fireEvent.click(screen.getByRole('switch', { name }));
  await flush();
};
const choose = async (name: string, value: string) => {
  await fireEvent.change(screen.getByRole('combobox', { name }), { target: { value } });
  await flush();
};

test('a_switch_saves_and_the_tray_can_change_it_too', async () => {
  await open('general');
  await flip(text.notify);
  expect(api.changeSettings).toHaveBeenCalledExactlyOnceWith({ notifications: false });
  expect((screen.getByRole('switch', { name: text.sound }) as HTMLButtonElement).disabled).toBe(true);
  saved = { ...saved, notifications: true };
  events['settings-changed']();
  await flush();
  expect(screen.getByRole('switch', { name: text.notify }).getAttribute('aria-checked')).toBe('true');
});

test('an_older_answer_does_not_undo_a_quick_second_click', async () => {
  await open('summaries');
  const old = structuredClone(saved);
  let answer = (_: [Data, Mac]) => {};
  vi.mocked(api.settings).mockReturnValueOnce(new Promise((ok) => (answer = ok)));
  events['settings-changed']();
  await pick(text.summary.length, text.summary.lengths.long);
  answer([old, { login: false, loginPossible: true, language: 'tr', version: '0.1.0', updates: true }]);
  await flush();
  await pick(text.summary.mails, '800');
  expect(saved.summary).toMatchObject({ length: 'long', mails: 'longer' });
});

test('a_new_version_is_looked_for_and_installed', async () => {
  const words = strings.update;
  const look = vi.spyOn(api, 'newVersion').mockResolvedValue(null);
  await open('general');
  const click = async (name: string) => {
    await fireEvent.click(screen.getByRole('button', { name }));
    await flush();
  };
  await click(words.look);
  expect(screen.getByText(words.newest)).toBeTruthy();
  look.mockResolvedValue({ version: '0.2.0', installs: true, page: '' });
  await click(words.look);
  expect(screen.getByText(words.found('0.2.0'))).toBeTruthy();
  const install = vi.spyOn(api, 'installUpdate').mockRejectedValueOnce('The download is damaged.').mockResolvedValue();
  await click(words.install);
  expect(screen.getByRole('alert').textContent).toBe('The download is damaged.');
  await click(words.install);
  expect(install).toHaveBeenCalledTimes(2);
  expect(screen.getByText(words.busy(null))).toBeTruthy();
  newVersion.set(null);
  updating.set(null);
});

test('open_at_login_is_asked_of_macos', async () => {
  const set = vi.spyOn(api, 'setOpenAtLogin').mockRejectedValue('not allowed');
  await open('general');
  await flip(text.login);
  expect(set).toHaveBeenCalledWith(true);
  expect(screen.getByRole('alert').textContent).toBe('not allowed');
});

test('images_undo_and_senders', async () => {
  vi.mocked(api.allowedSenders).mockResolvedValueOnce(['a@x.no', 'b@x.no']).mockResolvedValue(['b@x.no']);
  const forget = vi.spyOn(api, 'forgetSender').mockResolvedValue();
  await open('mail');
  await pick(text.undo, text.seconds(30));
  expect(api.changeSettings).toHaveBeenLastCalledWith({ undoSendSecs: 30 });
  await fireEvent.click(screen.getByRole('button', { name: `${text.remove}: a@x.no` }));
  await flush();
  expect(forget).toHaveBeenCalledWith(1, 'a@x.no');
  expect(screen.queryByText('a@x.no')).toBeNull();
  await pick(text.images, text.always);
  expect(api.changeSettings).toHaveBeenLastCalledWith({ alwaysShowImages: true });
  expect(screen.queryByText('b@x.no')).toBeNull();
});

test('summaries_keep_their_options_while_they_are_off', async () => {
  await open('summaries');
  expect(screen.getByText(text.summary.states.ready)).toBeTruthy();
  await pick(text.summary.length, text.summary.lengths.long);
  await pick(text.summary.language, 'Turkish');
  await pick(text.summary.when, text.summary.onRequest);
  const summary = { onRequest: true, translate: true, length: 'long', mails: 'most' };
  expect(saved).toMatchObject({ summaries: true, summary });
  await pick(text.summary.when, text.summary.off);
  expect(saved).toMatchObject({ summaries: false, summary });
  expect(screen.queryByRole('group', { name: text.summary.length })).toBeNull();
});

test('a_model_that_is_off_leads_to_system_settings', async () => {
  vi.mocked(api.summaryModel).mockResolvedValue('off');
  const go = vi.spyOn(api, 'openModelSettings').mockResolvedValue();
  await open('summaries');
  await fireEvent.click(screen.getByRole('button', { name: text.systemSettings }));
  expect(go).toHaveBeenCalled();
});

test('a_language_can_have_its_own_rule', async () => {
  const words = text.translation;
  await open('translation');
  expect(screen.getByText('English, Norwegian Bokmål')).toBeTruthy();
  await choose(words.add, 'de');
  expect(saved.translation.languages).toEqual({ de: 'never' });
  await choose('German', 'always');
  expect(saved.translation.languages).toEqual({ de: 'always' });
  await choose('German', '');
  expect(saved.translation.languages).toEqual({});
  await pick(words.others, text.never);
  expect(saved.translation).toEqual({ target: null, languages: {}, others: 'never' });
});

test('what_is_kept_can_be_deleted', async () => {
  const clear = vi.spyOn(api, 'clearKept').mockResolvedValue();
  await open('advanced');
  expect(screen.getByText('1,234 mails, 3.0 GB')).toBeTruthy();
  const button = (name: string) => screen.getByRole('button', { name: `${strings.delete}: ${name}` }) as HTMLButtonElement;
  expect(button(text.storage.translations).disabled).toBe(true);
  await fireEvent.click(button(text.storage.summaries));
  await flush();
  expect(clear).toHaveBeenCalledExactlyOnceWith(1, 'summaries');
  expect(api.storage).toHaveBeenCalledTimes(2);
});

test('arrow_keys_go_through_the_tabs', async () => {
  await open('general');
  const tab = (name: keyof typeof text.pages) => screen.getByRole('tab', { name: text.pages[name] });
  tab('general').focus();
  await fireEvent.keyDown(tab('general'), { key: 'ArrowLeft' });
  expect(tab('advanced').getAttribute('aria-selected')).toBe('true');
  expect(document.activeElement).toBe(tab('advanced'));
});

describe('two accounts', () => {
  const both = [
    { number: 1, email: 'a@x.no', open: true },
    { number: 2, email: 'b@x.no', open: true },
  ];
  beforeEach(() => accounts.set(both));

  test('each_has_its_own_storage', async () => {
    vi.mocked(api.storage).mockImplementation(async (n) => ({
      messages: n * 100,
      mailBytes: 1024,
      imageBytes: 0,
      summaries: n - 1,
      translations: 0,
    }));
    const clear = vi.spyOn(api, 'clearKept').mockResolvedValue();
    await open('advanced');
    expect(screen.getByText('100 mails, 1 KB')).toBeTruthy();
    expect(screen.getByText('200 mails, 1 KB')).toBeTruthy();
    expect(screen.getAllByText(text.storage.folder)).toHaveLength(1);
    const button = (email: string) =>
      screen.getByRole('button', { name: `${strings.delete}: ${text.storage.summaries}, ${email}` }) as HTMLButtonElement;
    expect(button('a@x.no').disabled).toBe(true);
    await fireEvent.click(button('b@x.no'));
    await flush();
    expect(clear).toHaveBeenCalledExactlyOnceWith(2, 'summaries');
  });

  test('a_sender_is_forgotten_only_in_its_account', async () => {
    vi.mocked(api.allowedSenders).mockImplementation(async () => ['news@x.no']);
    const forget = vi.spyOn(api, 'forgetSender').mockResolvedValue();
    await open('mail');
    expect(both.map(({ email }) => !!screen.getByText(text.sendersOf(email)))).toEqual([true, true]);
    await fireEvent.click(screen.getByRole('button', { name: `${text.remove}: news@x.no, b@x.no` }));
    await flush();
    expect(forget).toHaveBeenCalledExactlyOnceWith(2, 'news@x.no');
  });

  test('one_that_is_signed_out_offers_the_sign_in', async () => {
    vi.mocked(api.health).mockImplementation(async (n) => ({ ...healthy, problem: n === 2 ? { kind: 'signed_out' } : null }));
    await open('accounts');
    const again = (email: string) => screen.queryByRole('button', { name: `${strings.signInAgain}: ${email}` });
    expect([again('a@x.no'), !!again('b@x.no')]).toEqual([null, true]);
    await fireEvent.click(again('b@x.no')!);
    expect(get(signingIn)).toEqual({ again: both[1] });
    signingIn.set(null);
    events['sync-status']({ account: 1, ...healthy, problem: { kind: 'signed_out' } });
    events['sync-status']({ account: 2, ...healthy });
    await flush();
    expect([!!again('a@x.no'), again('b@x.no')]).toEqual([true, null]);
  });
});

describe('accounts', () => {
  const words = strings.accounts;
  const all = [
    { number: 1, email: 'a@x.no', open: true },
    { number: 2, email: 'b@x.no', open: false },
  ];
  const remove = async (email: string) => {
    await fireEvent.click(screen.getByRole('button', { name: `${words.remove}: ${email}` }));
    await flush();
  };
  const answer = async (name: string) => {
    await fireEvent.click(within(screen.getByRole('alertdialog')).getByRole('button', { name }));
    await flush();
  };

  beforeEach(async () => {
    vi.spyOn(api, 'accounts').mockResolvedValue(all);
    accounts.set(all);
    render(ConfirmDialog);
    await open('accounts');
  });

  test('one_can_be_added_or_signed_in_to_again', async () => {
    await fireEvent.click(screen.getByRole('button', { name: words.add }));
    expect(get(signingIn)).toEqual({ again: null });
    await fireEvent.click(screen.getByRole('button', { name: `${strings.signInAgain}: b@x.no` }));
    expect(get(signingIn)).toEqual({ again: all[1] });
    signingIn.set(null);
  });

  test('the_question_names_what_is_lost_and_cancel_keeps_the_account', async () => {
    const gone = vi.spyOn(api, 'removeAccount').mockResolvedValue();
    vi.spyOn(api, 'unsent').mockResolvedValue({ drafts: ['Lunch', '', 'c', 'd', 'e'], sends: ['Report'], actions: 0 });
    openComposer({ ...emptyDraft(), account: 1 });
    await remove('a@x.no');
    const asked = screen.getByRole('alertdialog').textContent;
    expect(asked).toContain(words.removeBody('a@x.no'));
    expect(screen.queryByText(words.removing)).toBeNull();
    expect(asked).toContain('1 mail that waits to be sent (“Report”); 5 drafts (“Lunch”, “(no subject)”, “c” and 2 more).');
    await answer(strings.cancel);
    expect(gone).not.toHaveBeenCalled();
    expect(get(composer)).not.toBeNull();

    vi.mocked(api.accounts).mockResolvedValue([all[1]]);
    await remove('a@x.no');
    await answer(words.remove);
    expect(gone).toHaveBeenCalledExactlyOnceWith(1);
    expect(get(composer)).toBeNull();
    expect(screen.queryByText('a@x.no')).toBeNull();
  });

  test('a_failure_is_explained_and_a_mail_of_another_account_stays_open', async () => {
    vi.spyOn(api, 'removeAccount').mockRejectedValue('sync-busy');
    vi.spyOn(api, 'unsent').mockResolvedValue({ drafts: [], sends: [], actions: 0 });
    openComposer({ ...emptyDraft(), account: 1 });
    await remove('b@x.no');
    expect(screen.getByRole('alertdialog').textContent).not.toContain('lost');
    await answer(words.remove);
    expect(screen.getByRole('alert').textContent).toBe(words.syncBusy);
    expect(get(composer)).not.toBeNull();
    expect(screen.getByText('b@x.no')).toBeTruthy();
  });
});
