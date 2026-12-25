import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';

const { getThread, loadBody, markRead, act, star, openLink, draftOfMessage, newReply, summaries, ...translation } = vi.hoisted(() => ({
  summaries: {
    summary: vi.fn(async (_id: string, _text: string | null): Promise<unknown> => ({ kind: 'none' })),
    summarize: vi.fn(),
    stopSummary: vi.fn(async () => {}),
  },
  translationOffer: vi.fn(async (): Promise<unknown> => null),
  translate: vi.fn(),
  stopTranslation: vi.fn(async () => {}),
  translationSettings: vi.fn(async () => ({ target: null, languages: { de: 'never' } })),
  setTranslationSettings: vi.fn(async () => {}),
  draftOfMessage: vi.fn(),
  newReply: vi.fn(),
  openLink: vi.fn(),
  getThread: vi.fn(),
  loadBody: vi.fn(),
  markRead: vi.fn(),
  act: vi.fn(),
  star: vi.fn(),
}));
vi.mock('./api', async (orig) => ({
  ...(await orig<typeof import('./api')>()),
  api: { getThread, loadBody, markRead, act, star, allowSender: vi.fn(), openLink, draftOfMessage, newReply, ...summaries, ...translation },
}));

import { get } from 'svelte/store';
import { emptyDraft } from './compose';
import { composer } from './composeStore';
import ThreadView from './ThreadView.svelte';
import { appearance } from './appearance';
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

test('a_star_goes_on_and_off_one_mail', async () => {
  star.mockReset().mockResolvedValue(undefined);
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  const t = thread('1', false);
  const older = { ...t.messages[0], msgid: 'old', starred: true };
  getThread.mockResolvedValue({ ...t, messages: [older, { ...t.messages[0], starred: false }] });
  render(ThreadView, { thrid: '1', onclose: () => {} });
  await flush();
  // The folded mail only shows its star.
  expect(screen.getAllByRole('img', { name: strings.starred })).toHaveLength(1);
  await fireEvent.click(screen.getByRole('button', { name: strings.actionTips.star }));
  await flush();
  expect(star.mock.calls).toEqual([['1m', true]]);
  // Not kept: it stays as it was.
  star.mockRejectedValue('x');
  await fireEvent.click(screen.getByRole('button', { name: strings.actionTips.unstar }));
  await flush();
  expect(star).toHaveBeenLastCalledWith('1m', false);
  expect(screen.getByRole('button', { name: strings.actionTips.unstar })).toBeTruthy();
});

test('no_star_in_trash_or_on_a_draft', async () => {
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  const none = () => expect(screen.queryByRole('button', { name: strings.actionTips.star })).toBeNull();
  getThread.mockResolvedValue(thread('1', false));
  const { unmount } = render(ThreadView, { thrid: '1', scope: 'trash', onclose: () => {} });
  await flush();
  none();
  unmount();
  const t = thread('2', false);
  getThread.mockResolvedValue({ ...t, messages: [{ ...t.messages[0], draft: true }] });
  render(ThreadView, { thrid: '2', onclose: () => {} });
  await flush();
  none();
});

test('full_width_follows_the_setting_at_once', async () => {
  getThread.mockResolvedValue(thread('1', false));
  const { container } = render(ThreadView, { thrid: '1', onclose: () => {} });
  await flush();
  const full = () => [...container.querySelectorAll('.page, .answer')].map((e) => e.classList.contains('full'));
  expect(full()).toEqual([false, false]);
  appearance.update((a) => ({ ...a, mailWidth: 'full' }));
  await flush();
  expect(full()).toEqual([true, true]);
  appearance.update((a) => ({ ...a, mailWidth: 'comfortable' }));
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

const words = strings.translation;
const offer = { source: 'nb', target: 'en', installed: true, always: false };
const src = () => (screen.getByTitle('Message') as HTMLIFrameElement).getAttribute('src');
const done = { kind: 'done', subject: 'Hello there', target: 'en' };

async function openForeign(o: object = offer) {
  translation.translationOffer.mockResolvedValue(o);
  translation.translate.mockReset().mockResolvedValue(done);
  translation.stopTranslation.mockClear();
  translation.setTranslationSettings.mockClear();
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam: false, attachments: [] });
  getThread.mockReset().mockResolvedValue({ thrid: '7', subject: 'Hei', scope: 'mail', messages: [mail('1', false)] });
  const view = render(ThreadView, { thrid: '7', onclose: () => {} });
  await flush();
  return view;
}

test('a_mail_is_translated_on_request_and_the_original_is_one_click_away', async () => {
  await openForeign();
  expect(translation.translate).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(words.translate('English')));
  await flush();
  expect(translation.translate).toHaveBeenCalledExactlyOnceWith('1', { plain: false, images: false, quotes: false });
  expect(src()).toBe('mail://localhost/msg/1.html?plain=0&images=0&quotes=0&lang=en');
  expect(screen.getByText('Hello there')).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Hei' })).toBeTruthy();

  await fireEvent.click(screen.getByText(words.original));
  await flush();
  expect(src()).toBe('mail://localhost/msg/1.html?plain=0&images=0');
  expect(screen.queryByText('Hello there')).toBeNull();
});

test('opening_the_history_translates_it_and_the_old_page_stays_until_then', async () => {
  await openForeign({ ...offer, always: true });
  const before = src();
  expect(before).toContain('lang=en');
  let finish = (_: unknown) => {};
  translation.translate.mockReturnValue(new Promise((ok) => (finish = ok)));
  const frame = screen.getByTitle('Message') as HTMLIFrameElement;
  window.dispatchEvent(new MessageEvent('message', { data: { quotes: 1 }, source: frame.contentWindow }));
  await flush();
  expect(translation.translate).toHaveBeenLastCalledWith('1', { plain: false, images: false, quotes: true });
  expect(src()).toBe(before);
  finish(done);
  await flush();
  expect(src()).toContain('&quotes=1&lang=en');
});

test('closing_a_mail_stops_its_translation', async () => {
  const view = await openForeign();
  translation.translate.mockReturnValue(new Promise(() => {}));
  await fireEvent.click(screen.getByText(words.translate('English')));
  await flush();
  expect(screen.getByText(words.busy)).toBeTruthy();
  view.unmount();
  expect(translation.stopTranslation).toHaveBeenCalledWith('1');
});

test('never_keeps_the_other_choices', async () => {
  await openForeign();
  await fireEvent.click(screen.getByText(words.never));
  await flush();
  expect(translation.setTranslationSettings).toHaveBeenCalledWith({ target: null, languages: { de: 'never', nb: 'never' } });
  expect(screen.queryByText(words.offer('Norwegian Bokmål'))).toBeNull();
});

test('a_missing_language_leads_to_the_settings_and_is_looked_for_again', async () => {
  await openForeign({ ...offer, installed: false, always: true });
  expect(translation.translate).not.toHaveBeenCalled();
  expect(screen.getByText(words.openSettings)).toBeTruthy();
  translation.translationOffer.mockResolvedValue(offer);
  await fireEvent.focus(window);
  await flush();
  expect(screen.getByText(words.translate('English'))).toBeTruthy();
});

test('reading_the_thread_again_does_not_translate_again', async () => {
  await openForeign({ ...offer, always: true });
  getThread.mockResolvedValue({ thrid: '7', subject: 'Hei', scope: 'mail', messages: [mail('1', false)] });
  await fireEvent.focus(window);
  await flush();
  expect(translation.translate).toHaveBeenCalledTimes(1);
});

test('the_focus_stays_in_the_bar', async () => {
  await openForeign();
  const button = screen.getByText(words.translate('English'));
  button.focus();
  await fireEvent.click(button);
  await flush();
  expect(document.activeElement).toBe(screen.getByText(words.original));
});

test('always_translates_once_the_language_is_there', async () => {
  await openForeign({ ...offer, installed: false, always: true });
  translation.translationOffer.mockResolvedValue({ ...offer, always: true });
  await fireEvent.focus(window);
  await flush();
  expect(screen.getByText(words.original)).toBeTruthy();
  await fireEvent.click(screen.getByText(words.original));
  await fireEvent.focus(window);
  await flush();
  expect(translation.translate).toHaveBeenCalledTimes(1);
});

test('never_is_not_undone_by_a_late_offer', async () => {
  await openForeign({ ...offer, installed: false });
  let finish = (_: unknown) => {};
  translation.translationOffer.mockReturnValue(new Promise((ok) => (finish = ok)));
  await fireEvent.focus(window);
  await fireEvent.click(screen.getByText(words.never));
  finish(offer);
  await flush();
  expect(screen.queryByText(words.never)).toBeNull();
});

async function openBeforeText(spam: boolean, draft: boolean, summaryRoom: number | null) {
  summaries.summarize.mockClear();
  summaries.stopSummary.mockClear();
  summaries.summary.mockClear();
  loadBody.mockReset().mockResolvedValue({ remoteCount: 0, spam, attachments: [], summaryRoom });
  getThread.mockReset().mockResolvedValue({ thrid: '7', subject: 'Roof', scope: 'mail', messages: [{ ...mail('1', false), draft }] });
  const view = render(ThreadView, { thrid: '7', onclose: () => {} });
  await flush();
  return view;
}

async function openLong(spam = false, draft = false, summaryRoom: number | null = null) {
  const view = await openBeforeText(spam, draft, summaryRoom);
  await sendText();
  return view;
}

async function sendText() {
  const frame = document.querySelector('iframe')!.contentWindow;
  window.dispatchEvent(new MessageEvent('message', { data: { text: 'What it shows' }, source: frame }));
  await flush();
}

/** Names and facts in it are elements of their own. */
const summaryText = () => screen.getByLabelText(strings.summary.title).querySelector('p')?.textContent;

test('a_summary_is_made_and_shown_as_text', async () => {
  let finish = (_: unknown) => {};
  summaries.summary.mockResolvedValue({ kind: 'possible', onRequest: false, room: 190 });
  summaries.summarize.mockReturnValue(new Promise((ok) => (finish = ok)));
  await openLong();
  expect(summaries.summarize).toHaveBeenCalledExactlyOnceWith('1', 'What it shows');
  expect(screen.getByText(strings.summary.busy)).toBeTruthy();
  finish('Ann <b>needs</b> a roof.');
  await flush();
  expect(summaryText()).toBe('Ann <b>needs</b> a roof.');
  expect(screen.getByText(strings.summary.done)).toBeTruthy();
  expect(screen.queryByText(strings.summary.busy)).toBeNull();
});

test('a_kept_summary_needs_no_model', async () => {
  summaries.summary.mockResolvedValue({ kind: 'done', text: 'Kept.' });
  await openLong();
  expect(screen.getByText('Kept.')).toBeTruthy();
  expect(summaries.summarize).not.toHaveBeenCalled();
});

test('on_request_a_summary_waits_for_a_click', async () => {
  summaries.summary.mockResolvedValue({ kind: 'possible', onRequest: true, room: 190 });
  summaries.summarize.mockResolvedValue('Ann needs a roof.');
  await openLong();
  expect(summaries.summarize).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByText(strings.summary.make));
  await flush();
  expect(summaries.summarize).toHaveBeenCalledExactlyOnceWith('1', 'What it shows');
  expect(summaryText()).toBe('Ann needs a roof.');
  expect(screen.queryByText(strings.summary.make)).toBeNull();
});

test('a_request_that_fails_gets_an_answer', async () => {
  summaries.summary.mockResolvedValue({ kind: 'possible', onRequest: true, room: 190 });
  summaries.summarize.mockResolvedValue(null);
  await openLong();
  await fireEvent.click(screen.getByText(strings.summary.make));
  await flush();
  expect(screen.getByText(strings.summary.failed)).toBeTruthy();
});

const card = () => screen.queryByLabelText(strings.summary.title);

test('a_mail_that_gets_no_summary_shows_no_card', async () => {
  for (const answer of [Promise.resolve({ kind: 'none' }), Promise.reject('signed-out')]) {
    summaries.summary.mockReturnValue(answer);
    // Also where one was expected.
    for (const room of [null, 190]) {
      const view = await openLong(false, false, room);
      expect(card()).toBeNull();
      view.unmount();
    }
  }
});

test('the_card_has_its_place_before_the_summary_comes', async () => {
  let finish = (_: unknown) => {};
  summaries.summary.mockImplementation(async (_, text) => (text === null ? { kind: 'none' } : { kind: 'possible', onRequest: false, room: 190 }));
  summaries.summarize.mockReturnValue(new Promise((ok) => (finish = ok)));
  await openBeforeText(false, false, 190);
  const place = card()!;
  const room = () => place.querySelector<HTMLElement>('.text')!.dataset.room!.length;
  expect(room()).toBe(190);
  expect(screen.getByText(strings.summary.busy)).toBeTruthy();
  await sendText();
  finish('Ann needs a roof.');
  await flush();
  expect(card()).toBe(place);
  expect(room()).toBe(190);
  expect(summaryText()).toBe('Ann needs a roof.');
});

test('a_summary_that_fails_leaves_the_card_in_its_place', async () => {
  summaries.summary.mockResolvedValue({ kind: 'possible', onRequest: false, room: 190 });
  for (const answer of [Promise.resolve(null), Promise.reject('no summary')]) {
    summaries.summarize.mockReturnValue(answer);
    const view = await openLong(false, false, 190);
    expect(screen.getByText(strings.summary.failed)).toBeTruthy();
    view.unmount();
  }
});

test('a_translation_that_opens_first_keeps_no_place', async () => {
  summaries.summary.mockResolvedValue({ kind: 'none' });
  translation.translationOffer.mockResolvedValueOnce({ ...offer, always: true });
  translation.translate.mockReset().mockResolvedValue(done);
  await openBeforeText(false, false, 190);
  await flush();
  expect(src()).toContain('lang=en');
  expect(card()).toBeNull();
});

test('a_place_for_a_mail_that_sends_no_text_closes', async () => {
  summaries.summary.mockResolvedValue({ kind: 'none' });
  await openBeforeText(false, false, 190);
  expect(card()).toBeTruthy();
  await vi.waitFor(() => expect(card()).toBeNull(), { timeout: 4000 });
});

test('closing_a_mail_stops_its_summary', async () => {
  summaries.summary.mockResolvedValue({ kind: 'possible', onRequest: false, room: 190 });
  summaries.summarize.mockReturnValue(new Promise(() => {}));
  const view = await openLong();
  view.unmount();
  expect(summaries.stopSummary).toHaveBeenCalledWith('1');
});

test('spam_and_drafts_get_no_summary', async () => {
  summaries.summary.mockResolvedValue({ kind: 'done', text: 'Kept.' });
  (await openLong(true)).unmount();
  (await openLong(false, true)).unmount();
  expect(summaries.summary).not.toHaveBeenCalled();
});
