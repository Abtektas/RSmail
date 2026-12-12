import type { Thread } from './api';
import { nextAfterRemoval, nextIndex } from './listNav';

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

const rows = (...ids: string[]) => ids.map((thrid) => ({ thrid }) as Thread);

test('next_after_removal_middle_takes_place', () => {
  expect(nextAfterRemoval(rows('a', 'b', 'c'), 'b', 1)).toBe(1);
  expect(nextAfterRemoval(rows('a', 'b', 'c'), 'a', 0)).toBe(0);
});

test('next_after_removal_last_goes_previous', () => {
  expect(nextAfterRemoval(rows('a', 'b', 'c'), 'c', 2)).toBe(1);
});

test('next_after_removal_only_row_and_unknown', () => {
  expect(nextAfterRemoval(rows('a'), 'a', 0)).toBe(-1);
  expect(nextAfterRemoval(rows('a', 'b'), 'zz', 1)).toBe(1);
});
