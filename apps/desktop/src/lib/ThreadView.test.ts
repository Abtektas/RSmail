import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { getThread, loadBody, markRead, act, openLink, draftOfMessage, newReply } = vi.hoisted(() => ({
  draftOfMessage: vi.fn(),
  newReply: vi.fn(),
  openLink: vi.fn(),
  getThread: vi.fn(),
  loadBody: vi.fn(),
  markRead: vi.fn(),
  act: vi.fn(),
}));
vi.mock('./api', async (orig) => ({
  ...(await orig<typeof import('./api')>()),
  api: { getThread, loadBody, markRead, act, allowSender: vi.fn(), openLink, draftOfMessage, newReply },
}));

import { get } from 'svelte/store';
import { emptyDraft } from './compose';
import { composer } from './composeStore';
import ThreadView from './ThreadView.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    await tick();
  }
};

// jsdom has none.
Element.prototype.scrollIntoView ??= () => {};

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

test('every_link_asks_before_opening', async () => {
  openLink.mockReset();
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockResolvedValue(thread('6', false));
  const onclose = vi.fn();
  render(ThreadView, { thrid: '6', onclose });
  await flush();
  const frame = (await screen.findByTitle('Message')) as HTMLIFrameElement;
  const click = async (open: string) => {
    // Link text equal to the target: there is no "harmless looking" shortcut.
    window.dispatchEvent(new MessageEvent('message', { data: { open, text: open }, source: frame.contentWindow }));
    await flush();
  };

  await click('file:///etc/passwd');
  expect(screen.queryByRole('alertdialog')).toBeNull();

  await click('https://a.example/x');
  expect(screen.getByText('a.example')).toBeTruthy();
  expect(screen.getByText('https://a.example/x')).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole('button', { name: strings.cancel }));
  expect(openLink).not.toHaveBeenCalled();
  await fireEvent.keyDown(document.body, { key: 'Escape' });
  expect(screen.queryByRole('alertdialog')).toBeNull();
  expect(onclose).not.toHaveBeenCalled();
  expect(openLink).not.toHaveBeenCalled();

  await click('mailto:a@b.no');
  await fireEvent.click(screen.getByRole('button', { name: strings.openLink }), { detail: 2 });
  expect(openLink).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('button', { name: strings.openLink }), { detail: 1 });
  expect(openLink).toHaveBeenCalledExactlyOnceWith('mailto:a@b.no');
  expect(screen.queryByRole('alertdialog')).toBeNull();
});

test('sender_name_cannot_reorder_the_address', async () => {
  const t = thread('7', false);
  const from = { name: '\u202E', address: 'moc.lapyap@liam.example', raw: '' };
  getThread.mockResolvedValue({ ...t, messages: t.messages.map((m) => ({ ...m, from })) });
  render(ThreadView, { thrid: '7', onclose: vi.fn() });
  await flush();
  expect((await screen.findByText(from.address)).tagName).toBe('BDI');
  expect(document.querySelector('.who b > bdi')?.textContent).toBe(from.name);
});

test('draft_in_a_thread_can_be_edited_and_is_not_replied_to', async () => {
  const t = thread('9', false);
  const mail = { ...t.messages[0], msgid: '20', draft: false };
  getThread.mockResolvedValue({ ...t, messages: [mail, { ...mail, msgid: '21', draft: true }] });
  loadBody.mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  draftOfMessage.mockResolvedValue({ ...emptyDraft(), id: '5' });
  newReply.mockRejectedValue('stop here');
  render(ThreadView, { thrid: '9', onclose: () => {} });
  await flush();
  expect(screen.getAllByText(strings.draftLabel)).toHaveLength(1);
  await fireEvent.click(screen.getByRole('button', { name: strings.editDraft }));
  await flush();
  expect(draftOfMessage).toHaveBeenCalledWith('21');
  expect(get(composer)?.draft.id).toBe('5');
  composer.set(null);
  await fireEvent.click(screen.getByRole('button', { name: /^Reply to / }));
  await flush();
  expect(newReply).toHaveBeenCalledWith('20', false);
});

const mail = (msgid: string, unread: boolean) => ({
  msgid,
  from: { name: 'Ann', address: 'ann@x.no', raw: '' },
  to: [],
  cc: [],
  date: 1,
  snippet: null,
  hasAttachments: false,
  unread,
  draft: false,
});

test('new_mail_shows_in_the_open_thread_and_is_read_once_in_sight', async () => {
  const focus = vi.spyOn(document, 'hasFocus').mockReturnValue(false);
  const thread = (...messages: ReturnType<typeof mail>[]) => ({ thrid: '7', subject: 'S', scope: 'mail', messages });
  markRead.mockReset().mockResolvedValue(undefined);
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockReset().mockResolvedValue(thread(mail('1', false)));
  const { rerender } = render(ThreadView, { thrid: '7', changed: 0, onclose: () => {} });
  await flush();

  getThread.mockResolvedValue(thread(mail('1', false), mail('2', true)));
  await rerender({ changed: 1 });
  await flush();
  expect(loadBody).toHaveBeenLastCalledWith('2');
  expect(markRead).not.toHaveBeenCalled();

  focus.mockReturnValue(true);
  await fireEvent.focus(window);
  await flush();
  expect(markRead).toHaveBeenCalledTimes(1);

  // "Mark as unread" on mail already seen stays.
  await rerender({ changed: 2 });
  await flush();
  expect(markRead).toHaveBeenCalledTimes(1);
  focus.mockRestore();
});
