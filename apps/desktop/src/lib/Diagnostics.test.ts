import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { onEvent } = vi.hoisted(() => ({ onEvent: vi.fn() }));
vi.mock('./api', async (orig) => ({ ...(await orig<typeof import('./api')>()), onEvent }));

import { api, type Diagnostics as Data } from './api';
import { accounts } from './accounts';
import Diagnostics from './Diagnostics.svelte';
import { strings } from './strings';

const text = strings.diag;
const now = () => Math.floor(Date.now() / 1000);

const fine = (): Data => ({
  health: {
    lastSuccessAt: now() - 120,
    connected: true,
    warning: null,
    pendingBodies: 0,
    syncBusy: false,
    pendingOps: 0,
    failedOps: 0,
    problem: null,
  },
  history: [],
  actions: [],
  notifications: 'allowed',
  version: '1.2.3',
});

const flush = async () => {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    await tick();
  }
};

let send: Record<string, (p: unknown) => void>;

async function show(data: Data) {
  const load = vi.spyOn(api, 'diagnostics').mockResolvedValue(data);
  render(Diagnostics);
  await flush();
  return load;
}

beforeEach(() => {
  send = {};
  onEvent.mockImplementation((name: string, cb: (p: unknown) => void) => {
    send[name] = cb;
    return Promise.resolve(() => {});
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  accounts.set([]);
});

test('a_working_sync_shows_no_problem', async () => {
  await show(fine());
  expect(screen.getByText(text.connected)).toBeTruthy();
  expect(screen.getByText(/\(2 min ago\)/)).toBeTruthy();
  expect(screen.getByText(text.none)).toBeTruthy();
  expect(screen.getByText(text.permission.allowed)).toBeTruthy();
  expect(screen.getByText('1.2.3')).toBeTruthy();
  expect(screen.getByText(text.noActions)).toBeTruthy();
  expect(screen.queryByText(text.openSettings)).toBeNull();
});

test('a_denied_permission_leads_to_system_settings', async () => {
  const open = vi.spyOn(api, 'openNotificationSettings').mockResolvedValue();
  const load = await show({ ...fine(), notifications: 'denied' });
  expect(screen.getByText(text.permission.denied)).toBeTruthy();
  await fireEvent.click(screen.getByText(text.openSettings));
  expect(open).toHaveBeenCalledWith();

  // Allowed there; the window gets the focus back.
  load.mockResolvedValue(fine());
  await fireEvent.focus(window);
  await flush();
  expect(screen.getByText(text.permission.allowed)).toBeTruthy();
});

test('a_failed_action_shows_its_error_as_plain_text', async () => {
  const error = 'rejected: <img src=x onerror="alert(1)"> <b>no</b>';
  await show({
    ...fine(),
    actions: [
      { kind: 'archive', failed: true, createdAt: now() - 2 * 3600, attempts: 3, error },
      { kind: 'new_kind', failed: false, createdAt: now(), attempts: 0, error: null },
    ],
  });
  const row = screen.getByText(text.kinds.archive).closest('tr')!;
  const cells = [...row.querySelectorAll('td')].map((c) => c.textContent);
  expect(cells).toEqual([text.kinds.archive, text.failed, '2 h', '3', error]);
  expect(row.querySelector('img, b')).toBeNull();
  expect(screen.getByText('new_kind')).toBeTruthy();
});

test('problems_are_plain_text_too', async () => {
  const detail = '<b>no route</b>';
  const data = fine();
  data.health = { ...data.health, connected: false, problem: { kind: 'failed', detail } };
  data.history = [
    { at: now(), problem: { kind: 'failed', detail }, warning: 'No successful sync for 5 min', pendingBodies: 0 },
    { at: now() - 60, problem: null, warning: null, pendingBodies: 7 },
  ];
  await show(data);
  expect(screen.getByText(text.notConnected)).toBeTruthy();
  expect(screen.getByText(detail)).toBeTruthy();
  expect(screen.getByText(`${detail} (No successful sync for 5 min)`)).toBeTruthy();
  expect(screen.getByText(text.syncedLeft(7))).toBeTruthy();
});

test('sync_now_waits_for_the_next_word_from_sync', async () => {
  const sync = vi.spyOn(api, 'syncNow').mockResolvedValue();
  const load = await show(fine());
  const button = screen.getByText<HTMLButtonElement>(text.syncNow);
  await fireEvent.click(button);
  await flush();
  expect(sync).toHaveBeenCalledOnce();
  expect(button.disabled).toBe(true);
  send['sync-status']({ account: 1 });
  await flush();
  expect(button.disabled).toBe(false);
  expect(load).toHaveBeenCalledTimes(2);

  sync.mockRejectedValue('sync is not running');
  await fireEvent.click(button);
  await flush();
  expect(screen.getByRole('alert').textContent).toBe('sync is not running');
  expect(button.disabled).toBe(false);
});

test('a_burst_of_events_loads_once_more', async () => {
  const load = await show(fine());
  for (let i = 0; i < 20; i++) send['threads-changed'](null);
  await flush();
  expect(load).toHaveBeenCalledTimes(3);
});

test('a_failed_button_keeps_its_message_and_leaves_sync_alone', async () => {
  vi.spyOn(api, 'syncNow').mockResolvedValue();
  vi.spyOn(api, 'showLogFile').mockRejectedValue('there is no log file');
  await show(fine());
  await fireEvent.click(screen.getByText(text.syncNow));
  await fireEvent.click(screen.getByText(text.showLog));
  send['threads-changed'](null);
  await flush();
  expect(screen.getByRole('alert').textContent).toBe('there is no log file');
  expect(screen.getByText(text.syncing)).toBeTruthy();
});

test('each_account_has_its_own_diagnostics', async () => {
  accounts.set([
    { number: 1, email: 'a@x.no', open: true },
    { number: 2, email: 'b@x.no', open: true },
  ]);
  const sync = vi.spyOn(api, 'syncNow').mockResolvedValue();
  let late = (_: Data) => {};
  const load = vi.spyOn(api, 'diagnostics').mockImplementation(async (n) => ({ ...fine(), version: `of ${n}` }));
  render(Diagnostics);
  await flush();
  expect(screen.getByText('of 1')).toBeTruthy();

  // An answer for the account before the choice comes too late.
  load.mockImplementationOnce(() => new Promise((ok) => (late = ok)));
  send['outbox-changed'](null);
  await flush();
  await fireEvent.change(screen.getByLabelText(strings.account), { target: { value: '2' } });
  late({ ...fine(), version: 'late' });
  await flush();
  expect(screen.queryByText('late')).toBeNull();
  expect(screen.getByText('of 2')).toBeTruthy();
  await fireEvent.click(screen.getByText(text.syncNow));
  expect(sync).toHaveBeenCalledExactlyOnceWith(2);
});
