import { expect, test } from 'vitest';
import { command, isLinux, linux } from './platform';

test('the window of Linux is told from the one of a Mac', () => {
  expect(isLinux('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15')).toBe(true);
  expect(isLinux('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)')).toBe(false);
});

test('the tests see the window of a Mac on every system', () => {
  expect(linux).toBe(false);
});

test('Ctrl is on Linux what Cmd is on a Mac', () => {
  const ctrl = new KeyboardEvent('keydown', { key: 'k', ctrlKey: true });
  const cmd = new KeyboardEvent('keydown', { key: 'k', metaKey: true });
  expect([command(ctrl, true), command(cmd, true)]).toEqual([true, false]);
  expect([command(ctrl, false), command(cmd, false)]).toEqual([false, true]);
});
