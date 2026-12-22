import type { DraftDto } from './api';
import { strings } from './strings';

/** Gmail's limit on the encoded message. */
export const MAX_SEND_BYTES = 25 * 1024 * 1024;
/** Autosave delay after the first unsaved change. */
export const AUTOSAVE_MS = 2000;

export function emptyDraft(): DraftDto {
  return {
    id: null,
    kind: 'new',
    to: [],
    cc: [],
    bcc: [],
    subject: '',
    html: '',
    text: '',
    inReplyTo: null,
    references: null,
    forwardOf: null,
    attachments: [],
    updatedAt: 0,
  };
}

/** `a@x.com` or `Name <a@x.com>`; the same rule the core applies. */
export function isAddress(s: string): boolean {
  const t = s.trim();
  const m = /<([^<>]*)>\s*$/.exec(t);
  const email = (m ? m[1] : t).trim();
  return /^[^\s@<>,]+@[^\s@<>,.]+(\.[^\s@<>,.]+)+$/.test(email);
}

/** Encoded size estimate: base64 attachments plus the body. */
export function encodedSize(d: DraftDto): number {
  const files = d.attachments.reduce((n, a) => n + Math.ceil(a.size / 3) * 4, 0);
  return files + d.html.length * 2;
}

/** Starts the quoted original in a reply or forward (set by the core). */
export const QUOTE_MARK = '<!--rsmail-quote-->';

/**
 * The typed part and the quoted original. The quote stays out of the
 * editor, whose schema would strip its tables and images.
 */
export function splitQuote(html: string): { typed: string; quote: string } {
  const i = html.indexOf(QUOTE_MARK);
  return i < 0 ? { typed: html, quote: '' } : { typed: html.slice(0, i), quote: html.slice(i) };
}

/** Why the draft cannot be sent, or `null` if it can. */
export function validate(d: DraftDto): string | null {
  const all = [...d.to, ...d.cc, ...d.bcc];
  if (all.length === 0) return strings.noRecipients;
  const bad = all.find((a) => !isAddress(a));
  if (bad !== undefined) return strings.badAddress(bad);
  if (encodedSize(d) > MAX_SEND_BYTES) return strings.tooLarge;
  return null;
}

/**
 * A draft being edited. Changes mark it dirty; it is saved `AUTOSAVE_MS`
 * after the first unsaved change and once more on close.
 */
export class DraftSession {
  draft: DraftDto;
  private dirty = false;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private saving: Promise<void> = Promise.resolve();

  constructor(
    draft: DraftDto,
    private readonly saveFn: (d: DraftDto) => Promise<DraftDto>,
  ) {
    this.draft = draft;
  }

  update(patch: Partial<DraftDto>) {
    this.draft = { ...this.draft, ...patch };
    this.dirty = true;
    this.timer ??= setTimeout(() => {
      this.timer = null;
      // The draft stays dirty: the next change or `close` saves again.
      this.save().catch(() => {});
    }, AUTOSAVE_MS);
  }

  /** Saves now if anything changed; saves run one at a time. A failed save does not block the next. */
  save(): Promise<void> {
    this.saving = this.saving.catch(() => {}).then(async () => {
      if (!this.dirty && this.draft.id !== null) return;
      this.dirty = false;
      const saved = await this.saveFn(this.draft).catch((e) => {
        this.dirty = true;
        throw e;
      });
      // Keep edits made while the save was in flight.
      this.draft = { ...this.draft, id: saved.id, updatedAt: saved.updatedAt };
    });
    return this.saving;
  }

  /** Stops the timer and saves pending changes. */
  async close(): Promise<void> {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (this.dirty) await this.save();
    else await this.saving;
  }
}
