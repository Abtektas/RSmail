import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftDto } from './api';
import { emptyDraft } from './compose';
import ReplyBox, { switchDraft } from './ReplyBox.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await tick();
  }
};

// jsdom has none.
Element.prototype.scrollIntoView ??= () => {};

const QUOTE = '<!--rsmail-quote--><p>On Mon, 14 Dec 2026 at 12:15, Ali wrote:</p><blockquote>orig text</blockquote>';
const pre = (over: Partial<DraftDto>): DraftDto => ({
  ...emptyDraft(),
  kind: 'reply',
  to: ['Ali <ali@x.com>'],
  subject: 'Re: hi',
  html: '<p></p>' + QUOTE,
  inReplyTo: '<m@x>',
  ...over,
});

/** A chip or a suggestion: name and address are elements of their own. */
const chip = (text: string) => (_: string, e: Element | null) =>
  e?.textContent === text && ['SPAN', 'BUTTON'].includes(e.tagName);

beforeEach(() => {
  vi.spyOn(api, 'saveDraft').mockImplementation(async (x: DraftDto) => ({ ...x, id: x.id ?? '3' }));
  vi.spyOn(api, 'addressSuggestions').mockResolvedValue([]);
  vi.spyOn(api, 'onFileDrop').mockResolvedValue(() => {});
});
afterEach(() => vi.restoreAllMocks());

test('reply_opens_under_thread_prefilled', async () => {
  const newReply = vi.spyOn(api, 'newReply').mockResolvedValue(pre({}));
  render(ReplyBox, { msgid: '42', mode: 'reply', onclose: vi.fn() });
  await flush();
  expect(newReply).toHaveBeenCalledWith('42', false);
  expect(screen.getByText(chip('Ali <ali@x.com>'))).toBeTruthy();
  // The quote stays folded and out of the editor.
  expect(screen.queryByText('orig text')).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: strings.showQuote }));
  expect(screen.getByText(/orig text/)).toBeTruthy();
});

test('reply_all_and_forward_switch', async () => {
  const newReply = vi
    .spyOn(api, 'newReply')
    .mockImplementation(async (_m, all) =>
      pre(all ? { kind: 'reply_all', cc: ['c@x.com'] } : {}),
    );
  const newForward = vi
    .spyOn(api, 'newForward')
    .mockResolvedValue(pre({ kind: 'forward', to: [], subject: 'Fwd: hi', html: '<p></p><!--rsmail-quote--><p>fwd hdr</p>' }));
  render(ReplyBox, { msgid: '42', mode: 'reply', onclose: vi.fn() });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.replyAll }));
  await flush();
  expect(newReply).toHaveBeenLastCalledWith('42', true);
  expect(screen.getByText('c@x.com')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: strings.forward }));
  await flush();
  expect(newForward).toHaveBeenCalledWith('42');
  expect(screen.queryByText(chip('Ali <ali@x.com>'))).toBeNull();
});

test('switch_keeps_typed_text_and_id', () => {
  const latest = pre({ id: '9', html: '<p>my words</p>' + QUOTE, attachments: [] });
  const fwd = pre({
    kind: 'forward',
    to: [],
    subject: 'Fwd: hi',
    html: '<p></p><!--rsmail-quote--><p>fwd hdr</p>',
    attachments: [{ blob: 'f', name: 'orig.pdf', mime: 'application/pdf', size: 1 }],
  });
  const { draft, quote } = switchDraft(latest, QUOTE, [], fwd);
  expect(draft.id).toBe('9');
  expect(draft.kind).toBe('forward');
  expect(draft.html).toBe('<p>my words</p><!--rsmail-quote--><p>fwd hdr</p>');
  expect(quote).toBe('<!--rsmail-quote--><p>fwd hdr</p>');
  expect(draft.attachments.map((a) => a.name)).toEqual(['orig.pdf']);
});

test('switch_goes_on_from_the_saved_draft', async () => {
  let rev = 0;
  vi.mocked(api.saveDraft).mockImplementation(async (x: DraftDto) => ({ ...x, id: x.id ?? '3', rev: ++rev }));
  vi.spyOn(api, 'newReply').mockImplementation(async (_m, all) => pre(all ? { cc: ['c@x.com'] } : {}));
  const { unmount } = render(ReplyBox, { msgid: '42', mode: 'reply', onclose: vi.fn() });
  await flush();
  // Typed and not saved yet when the mode changes.
  await fireEvent.input(screen.getByLabelText('To'), { target: { value: 'bob@x.com' } });
  await fireEvent.blur(screen.getByLabelText('To'));
  await fireEvent.click(screen.getByRole('button', { name: strings.replyAll }));
  await flush();
  unmount();
  await flush();
  const calls = vi.mocked(api.saveDraft).mock.calls.map(([d]) => [d.id, d.rev]);
  expect(calls).toEqual([
    [null, 0],
    ['3', 1],
  ]);
});

test('switch_keeps_the_sender_and_the_removed_mark', async () => {
  const latest = pre({ id: '9', rev: 4, from: 'Work <work@x.com>', removed: true });
  const { draft } = switchDraft(latest, QUOTE, [], pre({ kind: 'reply_all' }));
  expect(draft.from).toBe('Work <work@x.com>');
  expect(draft.removed).toBe(true);
});

test('switch_after_the_draft_was_sent_in_gmail_still_asks', async () => {
  vi.mocked(api.saveDraft).mockImplementation(async (x: DraftDto) => ({ ...x, id: '10', rev: 1 }));
  vi.spyOn(api, 'getDraft').mockResolvedValue(null);
  vi.spyOn(api, 'newReply').mockImplementation(async (_m, all) =>
    // Gone from Gmail while it was open and edited.
    pre(all ? { cc: ['c@x.com'] } : { id: '9', rev: 3 }),
  );
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  render(ReplyBox, { msgid: '42', mode: 'reply', onclose: vi.fn() });
  await flush();
  await fireEvent.input(screen.getByLabelText('To'), { target: { value: 'bob@x.com' } });
  await fireEvent.blur(screen.getByLabelText('To'));
  await fireEvent.click(screen.getByRole('button', { name: strings.replyAll }));
  await flush();
  await flush();
  expect(screen.getByText('c@x.com')).toBeTruthy();
  expect(screen.getByText(strings.draftRemoved)).toBeTruthy();
  void fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(send).not.toHaveBeenCalled();
});

test('a_failed_reply_can_be_tried_again', async () => {
  const newReply = vi.spyOn(api, 'newReply').mockRejectedValueOnce('offline').mockResolvedValue(pre({}));
  render(ReplyBox, { msgid: '42', mode: 'reply', onclose: vi.fn() });
  await flush();
  expect(screen.getByText('offline')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: strings.reply }));
  await flush();
  expect(newReply).toHaveBeenCalledTimes(2);
  expect(screen.queryByText('offline')).toBeNull();
  expect(screen.getByText(chip('Ali <ali@x.com>'))).toBeTruthy();
});

test('a_quote_with_unseen_text_is_open_and_can_be_left_out', async () => {
  vi.spyOn(api, 'newReply').mockResolvedValue(pre({}));
  const save = vi.spyOn(api, 'saveDraft').mockImplementation(async (x: DraftDto) => ({ ...x, id: '3' }));
  const { unmount } = render(ReplyBox, { msgid: '42', mode: 'reply', check: true, onclose: vi.fn() });
  await flush();
  expect(screen.getByText(strings.checkQuote)).toBeTruthy();
  expect(document.querySelector('.quote')?.textContent).toBe('On Mon, 14 Dec 2026 at 12:15, Ali wrote:\norig text');
  await fireEvent.click(screen.getByRole('button', { name: strings.dropQuote }));
  expect(screen.queryByText(strings.checkQuote)).toBeNull();
  expect(screen.queryByText(/orig text/)).toBeNull();
  unmount();
  await flush();
  expect(save).toHaveBeenCalled();
  expect(save.mock.lastCall?.[0].html).toBe('<p></p>');
});
