/** Messages a mail frame may send: its height, or a clicked link. */
export type FrameMessage = { h: number } | { open: string; text: string };

/**
 * Accepts a `message` event only from `frame` (the mail's own iframe
 * window) and only in the two shapes the pinned frame script sends. The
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
  if ('open' in d) {
    if (typeof d.open !== 'string' || d.open.length > 4096) return null;
    const text = typeof d.text === 'string' ? d.text.slice(0, 500) : '';
    return { open: d.open, text };
  }
  return null;
}

function host(s: string): string | null {
  try {
    const u = new URL(/^[a-z][a-z0-9+.-]*:/i.test(s) ? s : `https://${s}`);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
    return u.hostname.replace(/^www\./, '').toLowerCase();
  } catch {
    return null;
  }
}

/** The link text looks like a web address on another host than the target. */
export function linkMismatch(text: string, href: string): boolean {
  const t = text.trim();
  if (!/^(https?:\/\/)?[\w-]+(\.[\w-]+)+(\/\S*)?$/i.test(t)) return false;
  const shown = host(t);
  const target = host(href);
  if (!shown || !target) return false;
  return shown !== target && !target.endsWith(`.${shown}`);
}
