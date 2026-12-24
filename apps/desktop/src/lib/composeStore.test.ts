import { afterEach, expect, test } from 'vitest';
import { panels, takesDrop } from './composeStore';

const panel = (inUse: boolean) => ({ id: () => null, focus: () => {}, focused: () => inUse, discard: async () => {} });
afterEach(() => panels.clear());

test('a_dropped_file_goes_to_one_panel_only', () => {
  const [reply, mail] = [panel(false), panel(false)];
  panels.add(reply).add(mail);
  expect([reply, mail].map(takesDrop)).toEqual([false, true]);
  reply.focused = () => true;
  expect([reply, mail].map(takesDrop)).toEqual([true, false]);
});
