/** Messages a mail frame may send: its height, a clicked link, that the quoted history was opened, or the text it shows and whether it hides some. */
export type FrameMessage = { h: number } | { open: string } | { quotes: true } | { text: string; hidden: boolean };

/**
 * Accepts a `message` event only from `frame` (the mail's own iframe
 * window) and only in the shapes the pinned frame script sends. The
 * frame is untrusted mail content: everything else is dropped.
 */
export function acceptFrameMessage(ev: MessageEvent, frame: Window | null | undefined): FrameMessage | null {
  if (!frame || ev.source !== frame) return null;
  const d = ev.data as Record<string, unknown> | null;
  if (typeof d !== 'object' || d === null) return null;
  if ('h' in d) {
    const h = d.h;
    return typeof h === 'number' && Number.isFinite(h) && h > 0 && h < 200_000 ? { h } : null;
  }
  if ('quotes' in d) return { quotes: true };
  if ('open' in d) {
    if (typeof d.open !== 'string' || d.open.length > 4096) return null;
    // The script also sends the link text; it is not trustworthy and is dropped.
    return { open: d.open };
  }
  if ('text' in d) return typeof d.text === 'string' && d.text.length <= 8000 ? { text: d.text, hidden: d.hidden !== false } : null;
  return null;
}
