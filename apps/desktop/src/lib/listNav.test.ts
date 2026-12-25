import type { Thread } from './api';
import { nextAfterRemoval, nextIndex, removesRow, reselect } from './listNav';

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

test('removes_row_archive_only_in_inbox_views', () => {
  expect(removesRow('primary', 'archive')).toBe(true);
  expect(removesRow('promotions', 'archive')).toBe(true);
  expect(removesRow('all', 'archive')).toBe(false);
  expect(removesRow('sent', 'archive')).toBe(false);
});

test('removes_row_for_moves_not_flags', () => {
  for (const v of ['primary', 'all', 'sent'] as const) {
    expect(removesRow(v, 'trash')).toBe(true);
    expect(removesRow(v, 'spam')).toBe(true);
    expect(removesRow(v, 'mark_read')).toBe(false);
    expect(removesRow(v, 'mark_unread')).toBe(false);
    expect(removesRow(v, 'unstar')).toBe(false);
  }
  expect(removesRow('starred', 'unstar')).toBe(true);
  expect(removesRow('starred', 'archive')).toBe(false);
  expect(removesRow('trash', 'restore')).toBe(true);
  expect(removesRow('spam', 'not_spam')).toBe(true);
  // Waits for `threads-changed`: the user may cancel the dialog.
  expect(removesRow('trash', 'delete_forever')).toBe(false);
});
