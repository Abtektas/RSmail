import { formatListDate, formatRowDate } from './format';

const at = (s: string) => new Date(s).getTime() / 1000;

test('formats_list_dates', () => {
  const now = new Date('2026-12-11T15:30:00');
  expect(formatListDate(at('2026-12-11T09:05:00'), now)).toBe('09:05');
  expect(formatListDate(at('2026-12-10T23:59:00'), now)).toBe('Yesterday');
  expect(formatListDate(at('2026-12-09T08:00:00'), now)).toBe('9 Dec');
  expect(formatListDate(at('2026-01-01T00:00:00'), now)).toBe('1 Jan');
  expect(formatListDate(at('2025-12-09T08:00:00'), now)).toBe('9 Dec 2025');
});

import { senderName, senderNames } from './format';

test('formats_participants', () => {
  expect(senderNames('Ahmet Burak <a@x.com>')).toBe('Ahmet Burak');
  expect(senderNames('"Mona, Hauge" <m@x.no>')).toBe('Mona, Hauge');
  expect(senderNames('a@x.com')).toBe('a@x.com');
  expect(senderNames('<a@x.com>')).toBe('a@x.com');
  expect(senderNames('Ann <a@x.com>, Bob <b@y.com>')).toBe('Ann, Bob');
  expect(senderNames('')).toBe('');
  expect(senderNames('Ann <x> <a@x.com>')).toBe('Ann <x>');
  expect(senderNames('Ann>')).toBe('Ann>');
  const gap = ' '.repeat(300_000);
  const start = performance.now();
  expect(senderNames(`a${gap}b <a@x.com>`)).toBe(`a${gap}b`);
  expect(performance.now() - start).toBeLessThan(2000);
});

import { isExecutable } from './format';

test('flags_executable_attachments', () => {
  for (const n of ['Setup.app', 'x.PKG', 'run.command', 'a.sh', 'disk.dmg', 'invoice.webloc', 'a.url']) expect(isExecutable(n)).toBe(true);
  for (const n of ['a.pdf', 'photo.jpg', 'app.txt']) expect(isExecutable(n)).toBe(false);
});

test('sender_name_never_parses_the_raw_text', () => {
  const raw = 'PayPal <service@paypal.com> <x@evil.example>';
  expect(senderName({ name: 'Ann', address: 'a@x.com', raw: '' })).toBe('Ann');
  expect(senderName({ name: null, address: 'a@x.com', raw: '' })).toBe('a@x.com');
  expect(senderName({ name: null, address: null, raw })).toBe(raw);
});

test('row_dates_show_the_time_for_today_and_yesterday', () => {
  const now = new Date(2026, 11, 23, 14, 0);
  const unix = (d: number, h: number) => new Date(2026, 11, d, h, 5).getTime() / 1000;
  expect(formatRowDate(unix(23, 9), now)).toBe('09:05');
  expect(formatRowDate(unix(22, 19), now)).toBe('19:05');
  expect(formatRowDate(unix(21, 19), now)).toBe('21 Dec');
});
