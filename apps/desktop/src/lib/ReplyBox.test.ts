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
  expect(screen.getByText('Ali <ali@x.com>')).toBeTruthy();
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
  expect(screen.queryByText('Ali <ali@x.com>')).toBeNull();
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
