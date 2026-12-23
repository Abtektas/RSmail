import { fireEvent, render, screen } from '@testing-library/svelte';
import { get } from 'svelte/store';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftDto } from './api';
import Banner from './Banner.svelte';
import { emptyDraft } from './compose';
import ComposeHost from './ComposeHost.svelte';
import { composer, openComposer, sendDraft } from './composeStore';
import { strings } from './strings';
import Toast from './Toast.svelte';
import { hideToast, showToast } from './toast';

const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await tick();
  }
};

const handlers: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, cb: (e: { payload: unknown }) => void) => {
    handlers[name] = cb;
    return Promise.resolve(() => {});
  },
}));

const d = (over: Partial<DraftDto> = {}): DraftDto => ({ ...emptyDraft(), id: '5', to: ['a@x.com'], ...over });

beforeEach(() => {
  vi.spyOn(api, 'saveDraft').mockImplementation(async (x: DraftDto) => ({ ...x, id: x.id ?? '8' }));
  vi.spyOn(api, 'addressSuggestions').mockResolvedValue([]);
  vi.spyOn(api, 'onFileDrop').mockResolvedValue(() => {});
});
afterEach(() => {
  hideToast();
  composer.set(null);
  vi.useRealTimers();
  vi.restoreAllMocks();
});

test('send_shows_a_toast_and_undo_reopens', async () => {
  vi.useFakeTimers();
  vi.spyOn(api, 'send').mockResolvedValue(['77', 20]);
  const cancel = vi.spyOn(api, 'cancelSend').mockResolvedValue(true);
  vi.spyOn(api, 'getDraft').mockResolvedValue(d({ subject: 'back' }));
  render(Toast);
  await sendDraft('5', 1);
  await flush();
  expect(screen.getByText(strings.sendingUndo)).toBeTruthy();
  vi.advanceTimersByTime(20_000 - 1);
  await flush();
  expect(screen.getByText(strings.sendingUndo)).toBeTruthy();
  await fireEvent.click(screen.getByText(strings.undo));
  await flush();
  expect(cancel).toHaveBeenCalledWith('77');
  expect(get(composer)?.draft.subject).toBe('back');
  expect(screen.queryByText(strings.sendingUndo)).toBeNull();
});

test('undo_comes_back_after_another_toast', async () => {
  vi.useFakeTimers();
  vi.spyOn(api, 'send').mockResolvedValue(['77', 20]);
  const cancel = vi.spyOn(api, 'cancelSend').mockResolvedValue(true);
  vi.spyOn(api, 'getDraft').mockResolvedValue(d());
  render(Toast);
  await sendDraft('5', 1);
  vi.advanceTimersByTime(4000);
  showToast('Archived', null);
  await flush();
  expect(screen.queryByText(strings.sendingUndo)).toBeNull();
  vi.advanceTimersByTime(5000);
  await flush();
  expect(screen.getByText(strings.sendingUndo)).toBeTruthy();
  await fireEvent.click(screen.getByText(strings.undo));
  await flush();
  expect(cancel).toHaveBeenCalledWith('77');
  expect(screen.queryByText(strings.sendingUndo)).toBeNull();
});

test('toast_goes_after_the_chosen_time', async () => {
  vi.useFakeTimers();
  vi.spyOn(api, 'send').mockResolvedValue(['77', 20]);
  render(Toast);
  await sendDraft('5', 1);
  await flush();
  vi.advanceTimersByTime(20_000);
  await flush();
  expect(screen.queryByText(strings.sendingUndo)).toBeNull();
});

test('undo_after_start_says_already_sent', async () => {
  vi.spyOn(api, 'send').mockResolvedValue(['77', 20]);
  vi.spyOn(api, 'cancelSend').mockResolvedValue(false);
  const getDraft = vi.spyOn(api, 'getDraft');
  render(Toast);
  await sendDraft('5', 1);
  await flush();
  await fireEvent.click(screen.getByText(strings.undo));
  await flush();
  expect(screen.getByText(strings.alreadySent)).toBeTruthy();
  expect(getDraft).not.toHaveBeenCalled();
  expect(get(composer)).toBeNull();
});

test('send_failed_event_shows_banner_and_draft', async () => {
  render(Banner, { failures: true });
  await flush();
  handlers['send-failed']({ payload: { draftId: '5', reason: '550 no such user' } });
  await flush();
  expect(screen.getByText(strings.sendFailed('550 no such user'))).toBeTruthy();
});

test('opening_second_composer_keeps_first_as_draft', async () => {
  render(ComposeHost);
  openComposer(d({ id: null, subject: '' }));
  await flush();
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'first' } });
  openComposer(d({ id: '6', subject: 'second' }));
  await flush();
  const saved = vi.mocked(api.saveDraft).mock.calls.map((c) => c[0].subject);
  expect(saved).toContain('first');
  expect((screen.getByLabelText(strings.subject) as HTMLInputElement).value).toBe('second');
});

test('send_retrying_event_shows_banner', async () => {
  render(Banner, { failures: true });
  await flush();
  handlers['send-retrying']({ payload: { draftId: '5', reason: '421 try later' } });
  await flush();
  expect(screen.getByText(strings.sendRetrying('421 try later'))).toBeTruthy();
});

test('reopened_draft_keeps_quote_out_of_editor', () => {
  const quote = '<!--rsmail-quote--><p>On x wrote:</p><blockquote><table><tr><td>t</td></tr></table></blockquote>';
  openComposer(d({ kind: 'reply', html: '<p>typed</p>' + quote }));
  expect(get(composer)?.quote).toBe(quote);
});
