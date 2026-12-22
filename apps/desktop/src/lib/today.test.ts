import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { today } from './today';

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-22T23:59:00'));
});
afterEach(() => vi.useRealTimers());

const midnight = (day: string) => new Date(`${day}T00:00:00`).getTime();

test.each([
  ['visibility change', () => document.dispatchEvent(new Event('visibilitychange'))],
  ['focus', () => window.dispatchEvent(new Event('focus'))],
  ['timer', () => vi.advanceTimersByTime(30_000)],
])('a new day is told on %s', (_, wake) => {
  const seen: number[] = [];
  const off = today.subscribe((d) => seen.push(d));
  wake();
  vi.setSystemTime(new Date('2026-12-23T08:00:00'));
  wake();
  off();
  // The first wake, on the same day, told nothing.
  expect(seen).toEqual([midnight('2026-12-22'), midnight('2026-12-23')]);
});
