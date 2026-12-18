import { vi } from 'vitest';
import type { DraftDto } from './api';
import { AUTOSAVE_MS, DraftSession, MAX_SEND_BYTES, emptyDraft, isAddress, splitQuote, validate } from './compose';
import { cleanPastedHtml } from './editor';
import { strings } from './strings';

const draft = (over: Partial<DraftDto> = {}): DraftDto => ({ ...emptyDraft(), to: ['a@x.com'], ...over });

afterEach(() => vi.useRealTimers());

test('autosave_after_2s_when_dirty', async () => {
  vi.useFakeTimers();
  const save = vi.fn(async (d: DraftDto) => ({ ...d, id: '1' }));
  const s = new DraftSession(draft(), save);
  vi.advanceTimersByTime(5000);
  expect(save).not.toHaveBeenCalled(); // clean: nothing to save
  s.update({ subject: 'a' });
  s.update({ subject: 'ab' });
  vi.advanceTimersByTime(AUTOSAVE_MS - 1);
  expect(save).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(1));
  expect(save.mock.calls[0][0].subject).toBe('ab');
  await Promise.resolve();
  expect(s.draft.id).toBe('1');
  s.update({ subject: 'abc' });
  await s.close();
  expect(save).toHaveBeenCalledTimes(2);
  expect(save.mock.calls[1][0].id).toBe('1');
  vi.advanceTimersByTime(5000);
  expect(save).toHaveBeenCalledTimes(2); // close cancels the timer
});

test('close_without_changes_does_not_save', async () => {
  const save = vi.fn(async (d: DraftDto) => d);
  await new DraftSession(draft(), save).close();
  expect(save).not.toHaveBeenCalled();
});

test('send_blocked_without_recipient', () => {
  expect(validate(draft({ to: [] }))).toBe(strings.noRecipients);
  expect(validate(draft({ to: [], bcc: ['b@x.com'] }))).toBeNull();
  expect(validate(draft())).toBeNull();
});

test('bad_address_named', () => {
  expect(validate(draft({ cc: ['foo@'] }))).toBe(strings.badAddress('foo@'));
  expect(isAddress('Ali Veli <ali@x.com>')).toBe(true);
  expect(isAddress('ali@x')).toBe(false);
  expect(isAddress('a b@x.com')).toBe(false);
});

test('size_over_limit_blocks_send', () => {
  const big = { blob: 'b', name: 'big.bin', mime: 'application/octet-stream', size: MAX_SEND_BYTES };
  expect(validate(draft({ attachments: [big] }))).toBe(strings.tooLarge);
  const small = { ...big, size: 10 * 1024 * 1024 };
  expect(validate(draft({ attachments: [small] }))).toBeNull();
});

test('paste_is_sanitized', () => {
  expect(cleanPastedHtml('<p class="MsoNormal" style="mso-x">a</p>')).toBe('<p>a</p>');
  expect(cleanPastedHtml('<!-- x --><p><o:p></o:p><span style="color:red">b</span></p>')).toBe(
    '<p><span>b</span></p>',
  );
});

test('split_quote_at_mark', () => {
  expect(splitQuote('<p>a</p><!--rsmail-quote--><p>q</p>')).toEqual({
    typed: '<p>a</p>',
    quote: '<!--rsmail-quote--><p>q</p>',
  });
  expect(splitQuote('<p>a</p>')).toEqual({ typed: '<p>a</p>', quote: '' });
});
