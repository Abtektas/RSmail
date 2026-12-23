import { initials, tint } from './avatar';

test('initials_from_names_and_addresses', () => {
  expect(initials('Maren Solberg')).toBe('MS');
  expect(initials('Fjell & Tråd')).toBe('FT');
  expect(initials('jonas.rye@mail.example')).toBe('JR');
  expect(initials('"Ågot"')).toBe('Å');
  expect(initials('')).toBe('?');
  expect(initials('…')).toBe('?');
});

test('a_sender_keeps_its_tint', () => {
  expect(tint('Ann@x.no')).toBe(tint('ann@x.no'));
});
