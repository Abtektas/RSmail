import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftDto } from './api';
import { emptyDraft } from './compose';
import Composer from './Composer.svelte';
import ConfirmDialog from './ConfirmDialog.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await tick();
  }
};

beforeEach(() => {
  vi.spyOn(api, 'saveDraft').mockImplementation(async (d: DraftDto) => ({ ...d, id: d.id ?? '7' }));
  vi.spyOn(api, 'addressSuggestions').mockResolvedValue([]);
  vi.spyOn(api, 'onFileDrop').mockResolvedValue(() => {});
});
afterEach(async () => {
  if (screen.queryByText(strings.cancel)) await fireEvent.click(screen.getByText(strings.cancel));
  vi.restoreAllMocks();
});

test('send_blocked_without_recipient', async () => {
  const send = vi.spyOn(api, 'send').mockResolvedValue('1');
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  const button = screen.getByRole('button', { name: strings.send }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(screen.getByText(strings.noRecipients)).toBeTruthy();
  await fireEvent.click(button);
  expect(send).not.toHaveBeenCalled();
});

test('size_over_limit_blocks_send', async () => {
  const d: DraftDto = {
    ...emptyDraft(),
    to: ['a@x.com'],
    attachments: [{ blob: 'b', name: 'big.mov', mime: 'video/quicktime', size: 26 * 1024 * 1024 }],
  };
  render(Composer, { draft: d, onClose: vi.fn() });
  await flush();
  expect(screen.getByText(strings.tooLarge)).toBeTruthy();
  expect((screen.getByRole('button', { name: strings.send }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByText('big.mov')).toBeTruthy();
});

test('send_saves_then_queues', async () => {
  const send = vi.spyOn(api, 'send').mockResolvedValue('42');
  const onSent = vi.fn();
  const onClose = vi.fn();
  render(Composer, { draft: { ...emptyDraft(), to: ['a@x.com'] }, onClose, onSent });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(api.saveDraft).toHaveBeenCalled();
  expect(send).toHaveBeenCalledWith('7');
  expect(onSent).toHaveBeenCalledWith('42', '7');
  expect(onClose).toHaveBeenCalled();
});

test('discard_asks_confirm', async () => {
  const discard = vi.spyOn(api, 'discardDraft').mockResolvedValue();
  const onClose = vi.fn();
  render(ConfirmDialog);
  render(Composer, { draft: { ...emptyDraft(), id: '9', to: ['a@x.com'] }, onClose });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.discardDraft }));
  await flush();
  expect(screen.getByText(strings.discardTitle)).toBeTruthy();
  await fireEvent.click(screen.getByText(strings.cancel));
  await flush();
  expect(discard).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();

  await fireEvent.click(screen.getByRole('button', { name: strings.discardDraft }));
  await flush();
  await fireEvent.click(screen.getByText(strings.discard));
  await flush();
  expect(discard).toHaveBeenCalledWith('9');
  expect(onClose).toHaveBeenCalled();
});
