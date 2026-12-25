import { fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftDto, type EventName } from './api';
import * as events from '@tauri-apps/api/event';
import { accounts } from './accounts';
import { emptyDraft } from './compose';
import Composer from './Composer.svelte';
import { saveAll } from './composeStore';
import ConfirmDialog from './ConfirmDialog.svelte';
import { strings } from './strings';

/** The card was not asked for. */
const NO_KEY = { pin: null, pad: false };

const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await tick();
  }
};

/** What the window listens to, by event name. */
const listeners = new Map<string, () => void>();
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
const emit = async (name: EventName) => {
  listeners.get(name)?.();
  await flush();
};

// jsdom has no layout; the editor asks for it when it scrolls to the cursor.
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();
HTMLElement.prototype.scrollIntoView ??= () => {};

beforeEach(() => {
  listeners.clear();
  vi.mocked(events.listen).mockImplementation(async (name, cb) => {
    listeners.set(name, () => cb({ event: name, id: 0, payload: null as never }));
    return () => listeners.delete(name);
  });
  vi.spyOn(api, 'draftClosed').mockResolvedValue();
  vi.spyOn(api, 'saveDraft').mockImplementation(async (d: DraftDto) => ({ ...d, id: d.id ?? '7' }));
  vi.spyOn(api, 'addressSuggestions').mockResolvedValue([]);
  vi.spyOn(api, 'onFileDrop').mockResolvedValue(() => {});
});
afterEach(async () => {
  if (screen.queryByText(strings.cancel)) await fireEvent.click(screen.getByText(strings.cancel));
  vi.restoreAllMocks();
});

test('send_blocked_without_recipient', async () => {
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  const button = screen.getByRole('button', { name: strings.send }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(screen.getByText(strings.noRecipients)).toBeTruthy();
  await fireEvent.click(button);
  expect(send).not.toHaveBeenCalled();
});

test('size_over_limit_blocks_send', async () => {
  const d: DraftDto = {
    ...emptyDraft(),
    to: ['a@x.com'],
    attachments: [{ blob: 'b', name: 'big.mov', mime: 'video/quicktime', size: 26 * 1024 * 1024 }],
  };
  render(Composer, { draft: d, onClose: vi.fn() });
  await flush();
  expect(screen.getByText(strings.tooLarge)).toBeTruthy();
  expect((screen.getByRole('button', { name: strings.send }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByText('big.mov')).toBeTruthy();
});

test('send_saves_then_queues', async () => {
  const send = vi.spyOn(api, 'send').mockResolvedValue(['42', 10]);
  const onSent = vi.fn();
  const onClose = vi.fn();
  render(Composer, { draft: { ...emptyDraft(), to: ['a@x.com'] }, onClose, onSent });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(api.saveDraft).toHaveBeenCalled();
  expect(send).toHaveBeenCalledWith('7', 0, false, NO_KEY);
  expect(onSent).toHaveBeenCalledWith(['42', 10], '7');
  expect(onClose).toHaveBeenCalled();
});

test('discard_asks_confirm', async () => {
  const discard = vi.spyOn(api, 'discardDraft').mockResolvedValue();
  const onClose = vi.fn();
  render(ConfirmDialog);
  render(Composer, { draft: { ...emptyDraft(), id: '9', to: ['a@x.com'] }, onClose });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.discardDraft }));
  await flush();
  expect(screen.getByText(strings.discardTitle)).toBeTruthy();
  await fireEvent.click(screen.getByText(strings.cancel));
  await flush();
  expect(discard).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();

  await fireEvent.click(screen.getByRole('button', { name: strings.discardDraft }));
  await flush();
  await fireEvent.click(screen.getByText(strings.discard));
  await flush();
  expect(discard).toHaveBeenCalledWith('9', 0);
  expect(onClose).toHaveBeenCalled();
});

test('new_message_starts_in_to', async () => {
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  expect(document.activeElement).toBe(screen.getByLabelText('To'));
});

test('draft_with_a_recipient_starts_in_the_body', async () => {
  const { container } = render(Composer, { draft: { ...emptyDraft(), kind: 'reply', to: ['a@x.com'] }, onClose: vi.fn() });
  await flush();
  await new Promise((r) => requestAnimationFrame(r));
  expect(document.activeElement).toBe(container.querySelector('.editor-body'));
});

const escape = (el: Element) => fireEvent.keyDown(el, { key: 'Escape' });

test('escape_saves_the_draft_and_closes', async () => {
  const onClose = vi.fn();
  const { container } = render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
  // False: handled, so the thread behind stays open.
  expect(await escape(container.querySelector('.editor-body')!)).toBe(false);
  await flush();
  expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ subject: 'Hi' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_on_an_untouched_message_saves_nothing', async () => {
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  await escape(screen.getByLabelText('To'));
  await flush();
  expect(onClose).toHaveBeenCalled();
  expect(api.saveDraft).not.toHaveBeenCalled();
});

test('escape_keeps_the_panel_when_saving_fails_and_can_retry', async () => {
  vi.mocked(api.saveDraft).mockRejectedValueOnce('disk full');
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const subject = screen.getByLabelText(strings.subject);
  await fireEvent.input(subject, { target: { value: 'Hi' } });
  await escape(subject);
  await flush();
  expect(onClose).not.toHaveBeenCalled();
  expect(screen.getByText('disk full')).toBeTruthy();
  await escape(subject);
  await flush();
  expect(api.saveDraft).toHaveBeenLastCalledWith(expect.objectContaining({ subject: 'Hi' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_keeps_a_typed_recipient', async () => {
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const to = screen.getByLabelText('To');
  await fireEvent.input(to, { target: { value: 'bob' } });
  await escape(to);
  await flush();
  expect(onClose).not.toHaveBeenCalled(); // not an address yet
  // Same from another field: the text in To would be lost.
  await escape(screen.getByLabelText(strings.subject));
  await flush();
  expect(onClose).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(to);
  await fireEvent.input(to, { target: { value: 'bob@x.com' } });
  await escape(to);
  await flush();
  expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ to: ['bob@x.com'] }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test('escape_closes_suggestions_and_the_link_field_first', async () => {
  vi.mocked(api.addressSuggestions).mockResolvedValue(['bob@x.com']);
  const onClose = vi.fn();
  render(Composer, { draft: emptyDraft(), onClose });
  await flush();
  const to = screen.getByLabelText('To');
  await fireEvent.input(to, { target: { value: 'bo' } });
  await flush();
  expect(screen.getByRole('option')).toBeTruthy();
  await escape(to);
  await flush();
  expect(screen.queryByRole('option')).toBeNull();
  await fireEvent.input(to, { target: { value: '' } });

  await fireEvent.click(screen.getByRole('button', { name: strings.link }));
  await escape(screen.getByPlaceholderText(strings.linkPlaceholder));
  await flush();
  expect(screen.queryByPlaceholderText(strings.linkPlaceholder)).toBeNull();
  expect(onClose).not.toHaveBeenCalled();
});

const saved = (over: Partial<DraftDto> = {}): DraftDto => ({
  ...emptyDraft(),
  id: '9',
  rev: 3,
  to: ['a@x.com'],
  html: '<p>one</p>',
  ...over,
});

test('closing_uploads_the_draft', async () => {
  render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
  await escape(screen.getByLabelText(strings.subject));
  await flush();
  expect(api.draftClosed).toHaveBeenCalledWith('9');
});

test('opening_a_draft_changes_nothing', async () => {
  for (const html of ['<ul><li><p>a</p></li></ul>', '<div dir="ltr">x<br></div>', '<table><tr><td>x</td></tr></table>']) {
    const { unmount } = render(Composer, { draft: saved({ html }), onClose: vi.fn() });
    await flush();
    await new Promise((r) => requestAnimationFrame(r));
    unmount();
    await flush();
    expect(api.saveDraft, html).not.toHaveBeenCalled();
  }
});

test('gmail_version_replaces_an_untouched_panel', async () => {
  const fresh = saved({ rev: 4, html: '<p>phone</p>' });
  vi.spyOn(api, 'getDraft').mockResolvedValue(fresh);
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await new Promise((r) => requestAnimationFrame(r)); // the cursor is in the text now
  await emit('drafts-changed');
  expect(onreload).toHaveBeenCalledWith(fresh, expect.any(Number));
});

test('gmail_version_does_not_replace_unsaved_text', async () => {
  vi.spyOn(api, 'getDraft').mockResolvedValue(saved({ rev: 4 }));
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await fireEvent.input(screen.getByLabelText('To'), { target: { value: 'half typed' } });
  await emit('drafts-changed');
  await fireEvent.input(screen.getByLabelText('To'), { target: { value: '' } });
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
  await emit('drafts-changed');
  expect(onreload).not.toHaveBeenCalled();
});

test('skipped_reload_is_made_up_when_the_field_is_left', async () => {
  const fresh = saved({ rev: 4 });
  vi.spyOn(api, 'getDraft').mockResolvedValue(fresh);
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await new Promise((r) => requestAnimationFrame(r)); // the panel has set its own focus
  const subject = screen.getByLabelText(strings.subject);
  subject.focus();
  await emit('drafts-changed');
  expect(onreload).not.toHaveBeenCalled(); // it would take the focus
  subject.blur();
  await vi.waitFor(() => expect(onreload).toHaveBeenCalledWith(fresh, null));
});

test('send_of_a_changed_draft_shows_the_new_version', async () => {
  const fresh = saved({ rev: 4 });
  vi.spyOn(api, 'getDraft').mockResolvedValue(fresh);
  const send = vi.spyOn(api, 'send').mockRejectedValue('changed in Gmail');
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(send).toHaveBeenCalledWith('9', 3, false, NO_KEY);
  expect(onreload).toHaveBeenCalledWith(fresh, null);
});

test('reloaded_panel_leaves_the_focus_alone', async () => {
  const search = document.body.appendChild(document.createElement('input'));
  search.focus();
  render(Composer, { draft: saved(), onClose: vi.fn(), caret: null });
  await flush();
  await new Promise((r) => requestAnimationFrame(r));
  expect(document.activeElement).toBe(search);
  search.remove();
});

test('draft_deleted_in_gmail_stays_in_the_panel', async () => {
  vi.spyOn(api, 'getDraft').mockResolvedValue(null);
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await emit('drafts-changed');
  expect(onreload).not.toHaveBeenCalled();
  expect(screen.getByText('one')).toBeTruthy();
  expect(screen.getByText(strings.draftRemoved)).toBeTruthy();
  // It may have been sent there: ask before it goes out again.
  render(ConfirmDialog);
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(screen.getByText(strings.sendRemovedTitle)).toBeTruthy();
  expect(send).not.toHaveBeenCalled();
  await fireEvent.click(screen.getAllByRole('button', { name: strings.send }).at(-1)!);
  await flush();
  expect(api.saveDraft).toHaveBeenCalledWith(expect.objectContaining({ id: null, rev: 0, html: '<p>one</p>' }));
  expect(send).toHaveBeenCalledWith('7', 0, true, NO_KEY);
});

const paste = (el: Element, files: File[], data: Record<string, string> = {}) =>
  fireEvent.paste(el, { clipboardData: { files, items: [], types: [], getData: (t: string) => data[t] ?? '' } });

/** ProseMirror adds a helper `<img>` of its own. */
const PICTURE = '.editor-body img:not(.ProseMirror-separator)';

const png = () => {
  const f = new File([new Uint8Array([1, 2])], 'x.png', { type: 'image/png' });
  f.arrayBuffer ??= async () => new Uint8Array([1, 2]).buffer;
  return f;
};

test('pasted_image_is_saved_then_shown_inline', async () => {
  const image = { blob: 'b', name: 'image.png', mime: 'image/png', size: 2, contentId: 'ab@roligmail' };
  const add = vi.spyOn(api, 'addInlineImage').mockResolvedValue(image);
  const { container } = render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  await paste(container.querySelector('.editor-body')!, [png()]);
  await vi.waitFor(() => expect(container.querySelector(PICTURE)).toBeTruthy());
  expect(add).toHaveBeenCalledTimes(1);
  // Saved with the file before the text shows it: the window loads it from the draft.
  expect(vi.mocked(api.saveDraft).mock.calls[0][0].attachments).toEqual([image]);
  expect(container.querySelector(PICTURE)!.getAttribute('src')).toBe(
    'mail://localhost/draft-cid/9/ab%40roligmail',
  );
  expect(screen.queryByText('image.png')).toBeNull(); // not listed as a file
  await escape(container.querySelector('.editor-body')!);
  await flush();
  expect(vi.mocked(api.saveDraft).mock.lastCall![0].html).toContain('src="cid:ab@roligmail"');
});

test('pasted_text_with_a_picture_of_it_stays_text', async () => {
  const add = vi.spyOn(api, 'addInlineImage');
  const { container } = render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  const html = '<p>cells</p><img src="https://x.com/a.png"><img src="cid:other@x">';
  await paste(container.querySelector('.editor-body')!, [png()], { 'text/html': html, 'text/plain': 'cells' });
  await flush();
  expect(add).not.toHaveBeenCalled();
  expect(container.querySelector('.editor-body')!.textContent).toContain('cells');
  expect(container.querySelector(PICTURE)).toBeNull();
});

test('notice_until_the_text_is_edited', async () => {
  const table = '<table><tbody><tr><td>x</td></tr></tbody></table>';
  render(Composer, { draft: saved({ html: table }), onClose: vi.fn() });
  await flush();
  expect(screen.getByText(strings.simplifies)).toBeTruthy();
  // Other fields leave the text as it is.
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
  await escape(screen.getByLabelText(strings.subject));
  await flush();
  expect(vi.mocked(api.saveDraft).mock.lastCall![0].html).toBe(table);
});

test('send_waits_for_a_pasted_image', async () => {
  const image = { blob: 'b', name: 'image.png', mime: 'image/png', size: 2, contentId: 'ab@roligmail' };
  let stored!: (i: typeof image) => void;
  vi.spyOn(api, 'addInlineImage').mockReturnValue(new Promise((r) => (stored = r)));
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  const { container } = render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  await paste(container.querySelector('.editor-body')!, [png()]);
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(send).not.toHaveBeenCalled();
  stored(image);
  await vi.waitFor(() => expect(send).toHaveBeenCalled());
  expect(vi.mocked(api.saveDraft).mock.lastCall![0].html).toContain('cid:ab@roligmail');
});

test('failed_image_stops_the_send', async () => {
  vi.spyOn(api, 'addInlineImage').mockRejectedValue('too large');
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  const { container } = render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  // The send starts while the image is on its way.
  void paste(container.querySelector('.editor-body')!, [png()]);
  void fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await vi.waitFor(() => expect(screen.getByText(strings.pastedImageFailed('too large'))).toBeTruthy());
  await flush();
  expect(send).not.toHaveBeenCalled();
});

test('no_reload_while_the_file_picker_is_open', async () => {
  let picked!: (f: never[]) => void;
  vi.spyOn(api, 'pickAttachments').mockReturnValue(new Promise((r) => (picked = r)));
  vi.spyOn(api, 'getDraft').mockResolvedValue(saved({ rev: 4 }));
  const onreload = vi.fn();
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.attach }));
  await emit('drafts-changed');
  expect(onreload).not.toHaveBeenCalled();
  picked([]); // cancelled: now it is safe
  await vi.waitFor(() => expect(onreload).toHaveBeenCalled());
});

test('draft_removed_in_gmail_is_not_saved_again_on_close', async () => {
  vi.spyOn(api, 'getDraft').mockResolvedValue(null);
  const onClose = vi.fn();
  render(Composer, { draft: saved(), onClose, onreload: vi.fn() });
  await flush();
  await emit('drafts-changed');
  await fireEvent.click(screen.getByRole('button', { name: strings.closeComposer }));
  await flush();
  expect(onClose).toHaveBeenCalled();
  expect(api.saveDraft).not.toHaveBeenCalled();
});

test('edited_draft_that_was_sent_in_gmail_asks_before_sending', async () => {
  vi.spyOn(api, 'getDraft').mockResolvedValue(null);
  // The row is gone: the core makes a new draft of the text.
  vi.mocked(api.saveDraft).mockImplementation(async (d) => ({ ...d, id: '10', rev: 1 }));
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  render(ConfirmDialog);
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload: vi.fn() });
  await flush();
  await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'new' } });
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(screen.getByText(strings.sendRemovedTitle)).toBeTruthy();
  expect(send).not.toHaveBeenCalled();
});

test('replaced_panel_does_not_close_the_new_one', async () => {
  let picked!: (f: never[]) => void;
  vi.spyOn(api, 'pickAttachments').mockReturnValue(new Promise((r) => (picked = r)));
  const onClose = vi.fn();
  const { unmount } = render(Composer, { draft: saved(), onClose });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.attach }));
  await fireEvent.click(screen.getByRole('button', { name: strings.closeComposer }));
  unmount(); // another panel took its place
  picked([]);
  await flush();
  expect(api.draftClosed).toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
});

test('release_reports_a_file_that_failed', async () => {
  vi.spyOn(api, 'pickAttachments').mockRejectedValue('gone');
  const { component } = render(Composer, { draft: saved(), onClose: vi.fn() });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.attach }));
  await expect(component.release()).rejects.toBe('gone');
  await expect(component.release()).resolves.toMatchObject({ id: '9' });
});

test('edits_to_a_draft_sent_from_the_phone_ask_before_sending', async () => {
  // Not uploaded yet when it was sent there: the row stays, at the same revision.
  vi.spyOn(api, 'getDraft').mockResolvedValue(saved({ removed: true }));
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload: vi.fn() });
  render(ConfirmDialog);
  await flush();
  await emit('drafts-changed');
  expect(screen.getByText(strings.draftRemoved)).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(send).not.toHaveBeenCalled();
  await fireEvent.click(screen.getAllByRole('button', { name: strings.send }).at(-1)!);
  await flush();
  expect(send).toHaveBeenCalledWith('9', 3, true, NO_KEY);
});

test('removed_draft_opened_later_still_asks', async () => {
  const send = vi.spyOn(api, 'send').mockResolvedValue(['1', 10]);
  render(ConfirmDialog);
  render(Composer, { draft: saved({ removed: true }), onClose: vi.fn() });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(screen.getByText(strings.sendRemovedTitle)).toBeTruthy();
  expect(send).not.toHaveBeenCalled();
});

test('send_refused_as_removed_shows_the_notice', async () => {
  // Sent from the phone just before the click: the core knows first.
  vi.spyOn(api, 'send').mockRejectedValue('sent in Gmail');
  vi.spyOn(api, 'getDraft').mockResolvedValue(saved({ removed: true }));
  render(Composer, { draft: saved(), onClose: vi.fn(), onreload: vi.fn() });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.send }));
  await flush();
  expect(screen.getByText(strings.draftRemoved)).toBeTruthy();
});

test('discard_does_not_take_a_newer_gmail_version', async () => {
  const fresh = saved({ rev: 4, html: '<p>phone</p>' });
  vi.spyOn(api, 'getDraft').mockResolvedValue(fresh);
  const discard = vi.spyOn(api, 'discardDraft').mockRejectedValue('changed in Gmail');
  const onreload = vi.fn();
  const onClose = vi.fn();
  render(ConfirmDialog);
  render(Composer, { draft: saved(), onClose, onreload });
  await flush();
  await fireEvent.click(screen.getByRole('button', { name: strings.discardDraft }));
  await flush();
  await fireEvent.click(screen.getByText(strings.discard));
  await flush();
  // The core compares it: only the version on screen may go.
  expect(discard).toHaveBeenCalledWith('9', 3);
  expect(onreload).toHaveBeenCalledWith(fresh, null);
  expect(onClose).not.toHaveBeenCalled();
});

test('a_quit_saves_what_was_typed_a_moment_ago', async () => {
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  await fireEvent.input(screen.getByPlaceholderText(strings.subject), { target: { value: 'typed just now' } });
  const to = screen.getByLabelText('To');
  to.focus();
  await fireEvent.input(to, { target: { value: 'a@example.com' } });
  expect(api.saveDraft).not.toHaveBeenCalled();
  await saveAll();
  expect(vi.mocked(api.saveDraft).mock.lastCall?.[0]).toMatchObject({ subject: 'typed just now', to: ['a@example.com'] });
});

test('a_quit_saves_the_text_before_it_waits_for_a_file', async () => {
  let drop: (paths: string[]) => void = () => {};
  vi.spyOn(api, 'onFileDrop').mockImplementation(async (cb) => {
    drop = cb;
    return () => {};
  });
  vi.spyOn(api, 'attachFiles').mockReturnValue(new Promise(() => {}));
  render(Composer, { draft: emptyDraft(), onClose: vi.fn() });
  await flush();
  drop(['/tmp/large.zip']);
  await fireEvent.input(screen.getByPlaceholderText(strings.subject), { target: { value: 'typed just now' } });
  void saveAll();
  await flush();
  expect(vi.mocked(api.saveDraft).mock.lastCall?.[0]).toMatchObject({ subject: 'typed just now' });
});

test('with_two_accounts_the_sender_is_shown', async () => {
  const all = [1, 2].map((number) => ({ number, email: `u${number}@x.com`, open: true }));
  accounts.set([all[0]]);
  const { container } = render(Composer, { draft: { ...emptyDraft(), account: 2 }, onClose: vi.fn() });
  await flush();
  expect(container.textContent).not.toContain('@x.com');
  accounts.set(all);
  await flush();
  expect(container.textContent).toContain('u2@x.com');
  expect(container.textContent).not.toContain('u1@x.com');
  accounts.set([]);
});

describe('with two accounts', () => {
  const both = [
    { number: 1, email: 'a@x.no', open: true },
    { number: 2, email: 'b@x.no', open: true },
  ];
  beforeEach(() => accounts.set(both));
  afterEach(() => accounts.set([]));
  const field = () => screen.queryByLabelText(strings.from) as HTMLSelectElement | null;
  const choose = async (number: number) => {
    await fireEvent.change(field()!, { target: { value: String(number) } });
    await flush();
  };

  test('an_empty_mail_changes_its_sender_without_a_draft', async () => {
    const move = vi.spyOn(api, 'moveDraft');
    const onreload = vi.fn();
    render(Composer, { draft: emptyDraft(), onClose: vi.fn(), onreload });
    await flush();
    await choose(2);
    expect(onreload).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ account: 2, id: null }));
    expect(move).not.toHaveBeenCalled();
    expect(api.saveDraft).not.toHaveBeenCalled();
  });

  test('what_was_typed_is_saved_and_then_moves', async () => {
    const moved = { ...emptyDraft(), account: 2, id: '2-1', rev: 1 };
    const move = vi.spyOn(api, 'moveDraft').mockResolvedValue(moved);
    vi.mocked(api.saveDraft).mockImplementation(async (d) => ({ ...d, id: '1-7', rev: 4 }));
    const onreload = vi.fn();
    const { unmount } = render(Composer, { draft: { ...emptyDraft(), from: 'alias@x.no' }, onClose: vi.fn(), onreload });
    await flush();
    expect(field()!.selectedOptions[0].textContent).toBe('alias@x.no');
    await fireEvent.input(screen.getByLabelText(strings.subject), { target: { value: 'Hi' } });
    await choose(2);
    expect(api.saveDraft).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ account: 1, subject: 'Hi' }));
    expect(move).toHaveBeenCalledExactlyOnceWith('1-7', 4, 2);
    expect(onreload).toHaveBeenCalledExactlyOnceWith(moved);
    unmount();
    await flush();
    expect(api.saveDraft).toHaveBeenCalledTimes(1);
  });

  test('a_mail_that_did_not_move_stays_with_its_old_sender', async () => {
    vi.spyOn(api, 'moveDraft').mockRejectedValue('disk full');
    const send = vi.spyOn(api, 'send').mockResolvedValue(['1-1', 10]);
    const onreload = vi.fn();
    const draft = { ...emptyDraft(), id: '1-7', to: ['c@x.no'] };
    vi.spyOn(api, 'getDraft').mockResolvedValue(draft);
    render(Composer, { draft, onClose: vi.fn(), onreload });
    await flush();
    await choose(2);
    expect(screen.getByText('disk full')).toBeTruthy();
    expect(field()!.value).toBe('1');
    expect(onreload).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByRole('button', { name: strings.send }));
    await flush();
    expect(send).toHaveBeenCalledWith('1-7', 0, false, NO_KEY);
  });

  test('an_answer_and_a_single_account_have_no_choice', async () => {
    const props = { onClose: vi.fn(), onreload: vi.fn() };
    const answer = render(Composer, { draft: { ...emptyDraft(), kind: 'reply', inReplyTo: '<m@x>' }, ...props });
    await flush();
    expect(field()).toBeNull();
    expect(screen.getByText(strings.fromAddress('a@x.no'))).toBeTruthy();
    answer.unmount();
    accounts.set([both[0], { ...both[1], open: false }]);
    render(Composer, { draft: emptyDraft(), ...props });
    await flush();
    expect(field()).toBeNull();
  });
});
