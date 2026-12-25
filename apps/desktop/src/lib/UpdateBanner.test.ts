import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { onEvent } = vi.hoisted(() => ({ onEvent: vi.fn() }));
vi.mock('./api', async (orig) => ({ ...(await orig<typeof import('./api')>()), onEvent }));

import { api, type Mac } from './api';
import { defaults } from './settings/testSettings';
import { strings } from './strings';
import UpdateBanner from './UpdateBanner.svelte';
import { later, newVersion, updating } from './updates';

const text = strings.update;
const mac: Mac = { login: false, loginPossible: true, language: 'en', version: '0.1.0', updates: true };
let progress: (percent: number) => void;

const flush = async () => {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    await tick();
  }
};
const status = () => screen.queryByRole('status')?.textContent;

beforeEach(() => {
  onEvent.mockImplementation(async (_: string, cb: typeof progress) => {
    progress = cb;
    return () => {};
  });
  vi.spyOn(api, 'settings').mockResolvedValue([defaults, mac]);
  vi.spyOn(api, 'newVersion').mockResolvedValue({ version: '0.2.0', installs: true, page: 'https://x.no/v0.2.0' });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  newVersion.set(null);
  later.set(null);
  updating.set(null);
});

test('an_update_shows_its_progress', async () => {
  const install = vi.spyOn(api, 'installUpdate').mockResolvedValue();
  render(UpdateBanner);
  await flush();
  expect(status()).toContain(text.found('0.2.0'));
  await fireEvent.click(screen.getByText(text.install));
  expect(install).toHaveBeenCalledOnce();
  progress(40);
  await flush();
  expect(status()).toBe(text.busy(40));
});

test('later_hides_only_this_version', async () => {
  vi.useFakeTimers();
  render(UpdateBanner);
  await flush();
  await fireEvent.click(screen.getByText(text.later));
  expect(status()).toBeUndefined();
  vi.mocked(api.newVersion).mockResolvedValue({ version: '0.3.0', installs: true, page: '' });
  vi.advanceTimersByTime(24 * 60 * 60 * 1000);
  await flush();
  expect(status()).toContain(text.found('0.3.0'));
});

test('where_it_cannot_install_it_shows_the_download', async () => {
  vi.mocked(api.newVersion).mockResolvedValue({ version: '0.2.0', installs: false, page: 'https://x.no/v0.2.0' });
  const go = vi.spyOn(api, 'openLink').mockResolvedValue();
  render(UpdateBanner);
  await flush();
  await fireEvent.click(screen.getByText(text.download));
  expect(go).toHaveBeenCalledExactlyOnceWith('https://x.no/v0.2.0');
});

test.each([
  [{ ...defaults, lookForUpdates: false }, mac],
  [defaults, { ...mac, updates: false }],
])('it_does_not_ask_when_it_should_not', async (settings, mac) => {
  vi.mocked(api.settings).mockResolvedValue([settings, mac]);
  render(UpdateBanner);
  await flush();
  expect(api.newVersion).not.toHaveBeenCalled();
});
