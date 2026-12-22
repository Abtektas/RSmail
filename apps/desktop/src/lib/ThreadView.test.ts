import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { getThread, loadBody, markRead, act } = vi.hoisted(() => ({
  getThread: vi.fn(),
  loadBody: vi.fn(),
  markRead: vi.fn(),
  act: vi.fn(),
}));
vi.mock('./api', async (orig) => ({
  ...(await orig<typeof import('./api')>()),
  api: { getThread, loadBody, markRead, act, allowSender: vi.fn(), openLink: vi.fn() },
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
        from: { name: 'Ann', address: 'ann@x.no', raw: '' },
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
    messages: [{ msgid: '10', from: { name: 'X', address: 'x@spam.example', raw: '' }, to: [], cc: [], date: 1, snippet: null, hasAttachments: false }],
  });
  loadBody.mockReset();
  loadBody.mockResolvedValue({ remoteCount: 3, spam: true, attachments: [] });
  render(ThreadView, { thrid: '8', onclose: () => {} });
  await flush();
  await screen.findByText(strings.imagesBlocked(3));
  expect(screen.queryByRole('button', { name: strings.showImages })).toBeNull();
});

function thread(id: string, unread: boolean, scope = 'mail') {
  return {
    thrid: id,
    subject: 'Hi',
    scope,
    messages: [{ msgid: id + 'm', from: { name: 'A', address: 'a@x.no', raw: '' }, to: [], cc: [], date: 1, snippet: null, hasAttachments: false, unread }],
  };
}

test('marks_read_once_on_open', async () => {
  markRead.mockReset().mockResolvedValue(undefined);
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockResolvedValue(thread('1', true));
  const r = render(ThreadView, { thrid: '1', onclose: () => {} });
  await flush();
  expect(markRead).toHaveBeenCalledTimes(1);
  expect(markRead).toHaveBeenCalledWith('1');
  r.unmount();
  getThread.mockResolvedValue(thread('2', false));
  render(ThreadView, { thrid: '2', onclose: () => {} });
  await flush();
  expect(markRead).toHaveBeenCalledTimes(1);
});

test('archive_closes_view', async () => {
  const onclose = vi.fn();
  act.mockReset().mockResolvedValue(['t']);
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockResolvedValue(thread('3', false));
  render(ThreadView, { thrid: '3', onclose });
  await flush();
  await fireEvent.click(await screen.findByRole('button', { name: strings.actionTips.archive }));
  await flush();
  expect(act).toHaveBeenCalledWith('3', 'mail', 'archive');
  expect(onclose).toHaveBeenCalledTimes(1);
});

test('toolbar_follows_scope_prop_over_thread_scope', async () => {
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockResolvedValue(thread('4', false, 'mail'));
  render(ThreadView, { thrid: '4', scope: 'trash', onclose: () => {} });
  await flush();
  await screen.findByRole('button', { name: strings.actionTips.restore });
  expect(screen.queryByRole('button', { name: strings.actionTips.archive })).toBeNull();
});

test('failed_action_keeps_view_open', async () => {
  const onclose = vi.fn();
  act.mockReset().mockRejectedValue(new Error('x'));
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockResolvedValue(thread('5', false));
  render(ThreadView, { thrid: '5', onclose });
  await flush();
  await fireEvent.click(await screen.findByRole('button', { name: strings.actionTips.trash }));
  await flush();
  expect(onclose).not.toHaveBeenCalled();
});
