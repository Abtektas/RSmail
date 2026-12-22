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
  expect(send).toHaveBeenCalledWith('7', 0);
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

test('new_message_starts_in_to', async () => {
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  expect(document.activeElement).toBe(screen.getByLabelText('To'));
});

test('draft_with_a_recipient_starts_in_the_body', async () => {
  const { container } = render(Composer, { draft: { ...emptyDraft(), kind: 'reply', to: ['a@x.com'] }, onClose: vi.fn() });
  await flush();
  await new Promise((r) => requestAnimationFrame(r));
  expect(document.activeElement).toBe(container.querySelector('.editor-body'));
});

const escape = (el: Element) => fireEvent.keyDown(el, { key: 'Escape' });

test('escape_saves_the_draft_and_closes', async () => {
  const onClose = vi.fn();
  const { container } = render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
  // False: handled, so the thread behind stays open.
  expect(await escape(container.querySelector('.editor-body')!)).toBe(false);
  await flush();
  expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ subject: 'Hi' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_on_an_untouched_message_saves_nothing', async () => {
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  await escape(screen.getByLabelText('To'));
  await flush();
  expect(onClose).toHaveBeenCalled();
  expect(api.saveDraft).not.toHaveBeenCalled();
});

test('escape_keeps_the_panel_when_saving_fails_and_can_retry', async () => {
  vi.mocked(api.saveDraft).mockRejectedValueOnce('disk full');
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const subject = screen.getByLabelText(strings.subject);
  await fireEvent.input(subject, { target: { value: 'Hi' } });
  await escape(subject);
  await flush();
  expect(onClose).not.toHaveBeenCalled();
  expect(screen.getByText('disk full')).toBeTruthy();
  await escape(subject);
  await flush();
  expect(api.saveDraft).toHaveBeenLastCalledWith(expect.objectContaining({ subject: 'Hi' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_keeps_a_typed_recipient', async () => {
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const to = screen.getByLabelText('To');
  await fireEvent.input(to, { target: { value: 'bob' } });
  await escape(to);
  await flush();
  expect(onClose).not.toHaveBeenCalled(); // not an address yet
  // Same from another field: the text in To would be lost.
  await escape(screen.getByLabelText(strings.subject));
  await flush();
  expect(onClose).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(to);
  await fireEvent.input(to, { target: { value: 'bob@x.com' } });
  await escape(to);
  await flush();
  expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ to: ['bob@x.com'] }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_closes_suggestions_and_the_link_field_first', async () => {
  vi.mocked(api.addressSuggestions).mockResolvedValue(['bob@x.com']);
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const to = screen.getByLabelText('To');
  await fireEvent.input(to, { target: { value: 'bo' } });
  await flush();
  expect(screen.getByRole('option')).toBeTruthy();
  await escape(to);
  await flush();
  expect(screen.queryByRole('option')).toBeNull();
  await fireEvent.input(to, { target: { value: '' } });

  await fireEvent.click(screen.getByRole('button', { name: strings.link }));
  await escape(screen.getByPlaceholderText(strings.linkPlaceholder));
  await flush();
  expect(screen.queryByPlaceholderText(strings.linkPlaceholder)).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
});
