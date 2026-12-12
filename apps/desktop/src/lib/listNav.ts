import type { Id, Thread } from './api';

export type NavKey = 'j' | 'k' | 'ArrowDown' | 'ArrowUp';

/** The row after a navigation key, clamped to the list; -1 for an empty list. */
export function nextIndex(current: number, key: NavKey, length: number): number {
  if (length === 0) return -1;
  const step = key === 'j' || key === 'ArrowDown' ? 1 : -1;
  return Math.min(length - 1, Math.max(0, current + step));
}

export function isNavKey(key: string): key is NavKey {
  return key === 'j' || key === 'k' || key === 'ArrowDown' || key === 'ArrowUp';
}

/**
 * Index in the list without `removedThrid` of the row that takes its place,
 * or the previous row at the end; -1 if nothing is left. An unknown thread
 * leaves `selected` as it is.
 */
export function nextAfterRemoval(rows: Thread[], removedThrid: Id, selected: number): number {
  const at = rows.findIndex((t) => t.thrid === removedThrid);
  if (at < 0) return selected;
  return Math.min(at, rows.length - 2);
}

/** Selection after the list was replaced: follow `keepThrid`, else stay near `selected`. */
export function reselect(fresh: Thread[], keepThrid: Id | undefined, selected: number): number {
  const at = keepThrid ? fresh.findIndex((t) => t.thrid === keepThrid) : -1;
  if (at >= 0) return at;
  return Math.min(selected, fresh.length - 1);
}
