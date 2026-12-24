import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, expect, test, vi } from 'vitest';
import { api } from './api';
import Attachments from './Attachments.svelte';
import { strings } from './strings';

afterEach(() => vi.restoreAllMocks());

test('a_risky_file_opens_only_after_a_confirmation', async () => {
  const open = vi.spyOn(api, 'openAttachment').mockResolvedValue();
  const file = { mime: 'application/octet-stream', size: 1 };
  render(Attachments, {
    msgid: '1',
    items: [
      { ...file, idx: 1, name: 'a.pdf', risky: false },
      { ...file, idx: 2, name: 'b.iso', risky: true },
    ],
  });
  const [pdf, iso] = screen.getAllByRole('button', { name: strings.open });
  await fireEvent.click(pdf);
  expect(open).toHaveBeenLastCalledWith('1', 1, false);
  await fireEvent.click(iso);
  expect(open).toHaveBeenCalledTimes(1);
  await fireEvent.click(screen.getByRole('button', { name: strings.openAnyway }));
  expect(open).toHaveBeenLastCalledWith('1', 2, true);
});
