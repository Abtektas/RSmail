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
