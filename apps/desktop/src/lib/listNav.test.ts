import type { Thread } from './api';
import { nextAfterRemoval, nextIndex, reselect } from './listNav';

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

test('reselect_found_missing_empty', () => {
  expect(reselect(rows('a', 'b', 'c'), 'c', 0)).toBe(2);
  expect(reselect(rows('a', 'b'), 'x', 5)).toBe(1);
  expect(reselect(rows('a', 'b'), undefined, 1)).toBe(1);
  expect(reselect([], 'a', 0)).toBe(-1);
});

test('reselect_after_removed_selected_row_keeps_place', () => {
  const before = rows('a', 'b', 'c');
  const selected = nextAfterRemoval(before, 'b', 1); // local removal ran first
  expect(reselect(rows('a', 'c'), 'b', selected)).toBe(1); // refetch result without b
});
