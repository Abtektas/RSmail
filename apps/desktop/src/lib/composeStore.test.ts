import { afterEach, expect, test } from 'vitest';
import { panels, saveAll, takesDrop } from './composeStore';

const panel = (inUse: boolean) => ({
  id: () => null,
  focus: () => {},
  focused: () => inUse,
  save: async () => {},
  discard: async () => {},
});
afterEach(() => panels.clear());

test('a_dropped_file_goes_to_one_panel_only', () => {
  const [reply, mail] = [panel(false), panel(false)];
  panels.add(reply).add(mail);
  expect([reply, mail].map(takesDrop)).toEqual([false, true]);
  reply.focused = () => true;
  expect([reply, mail].map(takesDrop)).toEqual([true, false]);
});

test('before_a_quit_a_panel_that_cannot_save_does_not_stop_the_others', async () => {
  const saved: string[] = [];
  panels.add({ ...panel(false), save: () => Promise.reject(new Error('disk full')) });
  panels.add({
    ...panel(false),
    save: async () => {
      await Promise.resolve();
      saved.push('second');
    },
  });
  await saveAll();
  expect(saved).toEqual(['second']);
});
