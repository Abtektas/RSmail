/** A mail link, ready to be confirmed and opened. */
export type LinkTarget = {
  /** The exact string handed to the opener. */
  url: string;
  kind: 'web' | 'mail';
  /** Host of a web link (IDN as punycode), or the recipients of a mail link. */
  host: string;
  /** `url`, safe to display. */
  shown: string;
};

/** Makes control, bidi and other invisible format characters visible. */
export function visible(s: string): string {
  return s.replace(
    /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu,
    (c) => `[U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}]`,
  );
}

function decode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/** Non-ASCII domains as punycode, like the host of a web link. */
function asciiDomains(s: string): string {
  return s.replace(/@([^\s@,;<>"/\\?#:]*[^\x00-\x7F][^\s@,;<>"/\\?#:]*)/g, (all, domain) => {
    try {
      return `@${new URL(`http://${domain}`).hostname}`;
    } catch {
      return all;
    }
  });
}

/** An address as it is: no invisible characters, no look-alike domain. */
export function shownAddress(address: string): string {
  return visible(asciiDomains(address));
}

/** Every address a `mailto:` link fills in, including `?to=`, `cc` and `bcc`. */
function recipients(u: URL): string {
  const extra = u.search
    .slice(1)
    .split('&')
    .map((p) => p.split('='))
    .filter(([k]) => ['to', 'cc', 'bcc'].includes(decode(k).toLowerCase()))
    .map(([, ...v]) => v.join('='));
  return [u.pathname, ...extra].map(decode).map(asciiDomains).filter(Boolean).join(', ');
}

/**
 * The link as it will be opened, or `null` when it is not an `http`, `https`
 * or `mailto` URL (Rust checks the scheme again before opening).
 */
export function linkTarget(href: string): LinkTarget | null {
  let u: URL;
  try {
    u = new URL(href);
  } catch {
    return null;
  }
  const kind = u.protocol === 'mailto:' ? 'mail' : u.protocol === 'http:' || u.protocol === 'https:' ? 'web' : null;
  if (!kind || u.href.length > 4096) return null;
  const host = kind === 'web' ? u.host : recipients(u);
  return { url: u.href, kind, host: visible(host), shown: visible(u.href) };
}
