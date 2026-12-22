import { fireEvent, render, screen } from '@testing-library/svelte';
import { get } from 'svelte/store';
import { tick } from 'svelte';
import { vi } from 'vitest';
import { api, type DraftSummary } from './api';
import { emptyDraft } from './compose';
import { composer } from './composeStore';
import ConfirmDialog from './ConfirmDialog.svelte';
import DraftsView from './DraftsView.svelte';
import { strings } from './strings';

const flush = async () => {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await tick();
  }
};

const row = (id: string, subject: string, updatedAt: number): DraftSummary => ({
  id,
  kind: 'new',
  to: ['bob@x.com'],
  subject,
  preview: `about ${subject}`,
  attachments: 0,
  updatedAt,
  synced: true,
  syncError: null,
});

afterEach(async () => {
  if (screen.queryByText(strings.cancel)) await fireEvent.click(screen.getByText(strings.cancel));
  composer.set(null);
  vi.restoreAllMocks();
});

test('drafts_view_lists_and_reopens', async () => {
  vi.spyOn(api, 'listDrafts').mockResolvedValue([row('2', 'newer', 200), row('1', 'older', 100)]);
  vi.spyOn(api, 'getDraft').mockResolvedValue({ ...emptyDraft(), id: '1', subject: 'older' });
  const discard = vi.spyOn(api, 'discardDraft').mockResolvedValue();
  render(ConfirmDialog);
  render(DraftsView);
  await flush();
  const subjects = screen.getAllByTestId('draft-subject').map((e) => e.textContent);
  expect(subjects).toEqual(['newer', 'older']);
  expect(screen.getByText('about older')).toBeTruthy();

  await fireEvent.click(screen.getByText('older'));
  await flush();
  expect(get(composer)?.draft.id).toBe('1');

  await fireEvent.click(screen.getAllByRole('button', { name: strings.discardDraft })[0]);
  await flush();
  expect(screen.getByText(strings.discardTitle)).toBeTruthy();
  await fireEvent.click(screen.getByText(strings.discard));
  await flush();
  expect(discard).toHaveBeenCalledWith('2');
});

test('drafts_view_empty', async () => {
  vi.spyOn(api, 'listDrafts').mockResolvedValue([]);
  render(DraftsView);
  await flush();
  expect(screen.getByText(strings.noDrafts)).toBeTruthy();
});
