import type { ActionName } from './api';

export const STAR = 'm12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.9-5.2-2.8-5.2 2.8 1-5.9-4.3-4.1 5.9-.8Z';

/** Icon shapes (24x24 viewBox, stroke only) per action; shared by list rows and the thread toolbar. */
export const ACTION_ICONS: Record<ActionName, string[]> = {
  archive: ['M3 5h18v4H3z', 'M5 9v10h14V9', 'M10 13h4'],
  trash: ['M4 7h16', 'M9 7V4h6v3', 'M6 7l1 13h10l1-13'],
  mark_read: ['M3 7l9 6 9-6', 'M3 7v11h18V7', 'M3 7l9-4 9 4'],
  mark_unread: ['M3 6h18v12H3z', 'M3 6l9 7 9-7'],
  star: [STAR],
  unstar: [STAR],
  spam: ['M8 3h8l5 5v8l-5 5H8l-5-5V8z', 'M12 8v5', 'M12 16.5v.5'],
  not_spam: ['M5 12l5 5 9-10'],
  restore: ['M4 12a8 8 0 1 0 3-6.2', 'M4 4v5h5'],
  delete_forever: ['M5 5l14 14', 'M19 5L5 19'],
};
