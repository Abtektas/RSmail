import { nextIndex } from './listNav';

test('list_nav_clamps', () => {
  expect(nextIndex(4, 'j', 5)).toBe(4);
  expect(nextIndex(0, 'k', 5)).toBe(0);
  expect(nextIndex(1, 'j', 5)).toBe(2);
  expect(nextIndex(2, 'k', 5)).toBe(1);
  expect(nextIndex(1, 'ArrowDown', 5)).toBe(nextIndex(1, 'j', 5));
  expect(nextIndex(1, 'ArrowUp', 5)).toBe(nextIndex(1, 'k', 5));
  expect(nextIndex(-1, 'j', 5)).toBe(0);
  expect(nextIndex(0, 'j', 0)).toBe(-1);
});
