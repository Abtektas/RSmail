import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { getThread, loadBody } = vi.hoisted(() => ({ getThread: vi.fn(), loadBody: vi.fn() }));
vi.mock('./api', async (orig) => ({
  ...(await orig<typeof import('./api')>()),
  api: { getThread, loadBody, allowSender: vi.fn(), openLink: vi.fn() },
}));

import ThreadView from './ThreadView.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    await tick();
  }
};

test('body_error_shows_retry', async () => {
  getThread.mockResolvedValue({
    thrid: '7',
    subject: 'Hello',
    scope: 'mail',
    messages: [
      {
        msgid: '9',
        from: 'Ann <ann@x.no>',
        to: [],
        cc: [],
        date: 1,
        snippet: null,
        hasAttachments: false,
        attachments: [],
      },
    ],
  });
  loadBody.mockRejectedValueOnce('offline').mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  render(ThreadView, { thrid: '7', onclose: () => {} });
  await flush();
  const retry = await screen.findByRole('button', { name: strings.retry });
  expect(screen.getByText(strings.bodyFailed)).toBeTruthy();
  await fireEvent.click(retry);
  await flush();
  expect(loadBody).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole('button', { name: strings.retry })).toBeNull();
});

test('spam_hides_show_images', async () => {
  getThread.mockResolvedValue({
    thrid: '8',
    subject: 'Win',
    scope: 'mail',
    messages: [{ msgid: '10', from: 'X <x@spam.example>', to: [], cc: [], date: 1, snippet: null, hasAttachments: false }],
  });
  loadBody.mockReset();
  loadBody.mockResolvedValue({ remoteCount: 3, spam: true, attachments: [] });
  render(ThreadView, { thrid: '8', onclose: () => {} });
  await flush();
  await screen.findByText(strings.imagesBlocked(3));
  expect(screen.queryByRole('button', { name: strings.showImages })).toBeNull();
});
