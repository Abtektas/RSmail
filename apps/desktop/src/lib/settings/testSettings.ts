import type { Settings } from '../api';

/** The defaults of `settings.rs`, for tests. */
export const defaults: Settings = {
  notifications: true,
  showSenderAndSubject: true,
  notificationSound: true,
  appearance: { theme: 'system', density: 'comfortable', textSize: 'normal', mailWidth: 'comfortable' },
  translation: { target: null, languages: {}, others: null },
  summaries: true,
  summary: { onRequest: false, translate: false, length: 'normal', mails: 'most' },
  alwaysShowImages: false,
  undoSendSecs: 10,
  cardLibrary: null,
  lookForUpdates: true,
};
