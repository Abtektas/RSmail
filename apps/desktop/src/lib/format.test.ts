import { formatListDate } from './format';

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
