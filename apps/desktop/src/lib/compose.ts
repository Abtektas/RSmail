import { shownAccount, type DraftDto, type Id } from './api';
import { strings } from './strings';

/** Gmail's limit on the encoded message. */
export const MAX_SEND_BYTES = 25 * 1024 * 1024;
/** Autosave delay after the first unsaved change. */
export const AUTOSAVE_MS = 2000;

export function emptyDraft(): DraftDto {
  return {
    account: shownAccount(),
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
    rev: 0,
    from: null,
    removed: false,
    sign: false,
    encrypt: false,
  };
}

/** `a@x.com` or `Name <a@x.com>`; the same rule the core applies. */
export function isAddress(s: string): boolean {
  const t = s.trim();
  const m = /<([^<>]*)>\s*$/.exec(t);
  const email = (m ? m[1] : t).trim();
  return /^[^\s@<>,]+@[^\s@<>,.]+(\.[^\s@<>,.]+)+$/.test(email);
}

/** The name and the address of `Name <a@x.com>`, to show apart: a name could pose as the address. */
export function addressParts(s: string): { name: string; address: string } {
  const t = s.trim();
  const at = t.endsWith('>') ? t.lastIndexOf('<') : -1;
  return at < 0 ? { name: '', address: t } : { name: t.slice(0, at).trim(), address: t.slice(at + 1, -1) };
}

/**
 * Encoded size estimate: base64 attachments plus the body. An inline image
 * the text no longer shows is not sent.
 */
export function encodedSize(d: DraftDto): number {
  const sent = d.attachments.filter((a) => !a.contentId || d.html.includes(`cid:${a.contentId}`));
  const files = sent.reduce((n, a) => n + Math.ceil(a.size / 3) * 4, 0);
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

/** Tags the editor keeps. `div` and `span` only group. */
const KEPT_TAGS = new Set(
  'A B BLOCKQUOTE BR CODE DIV EM HR I IMG LI OL P S SPAN STRIKE STRONG DEL U UL'.split(' '),
);
const STYLING = ['style', 'color', 'bgcolor', 'align', 'face', 'size'];

/** Whether the editor would drop formatting or pictures from `html` on the first edit. */
export function losesFormatting(html: string): boolean {
  const body = new DOMParser().parseFromString(html, 'text/html').body;
  return [...body.querySelectorAll('*')].some(
    (el) =>
      !KEPT_TAGS.has(el.tagName) ||
      STYLING.some((a) => el.hasAttribute(a)) ||
      (el.tagName === 'IMG' && !el.getAttribute('src')?.startsWith('cid:')),
  );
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
  private inFlight = false;
  private saving: Promise<void> = Promise.resolve();

  constructor(
    draft: DraftDto,
    private readonly saveFn: (d: DraftDto) => Promise<DraftDto>,
    /** The text is now a draft of its own: `old` was changed in Gmail, or is gone. */
    private readonly onSplit: (old: Id) => void = () => {},
  ) {
    this.draft = draft;
  }

  /** Everything typed is saved. */
  get clean(): boolean {
    return !this.dirty && !this.inFlight;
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
      this.inFlight = true;
      const { id } = this.draft;
      const saved = await this.saveFn(this.draft)
        .catch((e) => {
          this.dirty = true;
          throw e;
        })
        .finally(() => (this.inFlight = false));
      // Keep edits made while the save was in flight.
      this.draft = { ...this.draft, id: saved.id, rev: saved.rev, updatedAt: saved.updatedAt };
      if (id !== null && saved.id !== id) this.onSplit(id);
    });
    return this.saving;
  }

  /** The saved draft is gone (sent or deleted in Gmail): the next save makes a new one. */
  detach() {
    this.draft = { ...this.draft, id: null, rev: 0, removed: true };
  }

  /** Gmail's copy was sent or deleted; the draft itself is still saved here. */
  markRemoved() {
    this.draft = { ...this.draft, removed: true };
  }

  /** Stops the timer and saves pending changes, also those made while it saves. */
  async close(): Promise<void> {
    do {
      if (this.timer !== null) clearTimeout(this.timer);
      this.timer = null;
      if (this.dirty) await this.save();
      else await this.saving;
    } while (!this.clean);
  }
}
