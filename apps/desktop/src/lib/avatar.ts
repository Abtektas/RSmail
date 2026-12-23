/** Calm tints; dark text is readable on each of them in both themes. */
const TINTS = ['#a9cdf2', '#bfe0c8', '#f2d2a2', '#c9d3df', '#f0bfb5', '#d8d3b0'];

/** Up to two initials of a name or an address; `?` when it has no letter or digit. */
export function initials(name: string): string {
  const words = name.replace(/@.*/, '').split(/[\s._-]+/);
  const firsts = words.map((w) => w.match(/[\p{L}\p{N}]/u)?.[0]).filter((c) => c !== undefined);
  return firsts.slice(0, 2).join('').toUpperCase() || '?';
}

/** The same sender always gets the same tint. */
export function tint(key: string): string {
  let h = 0;
  for (const c of key.toLowerCase()) h = (h * 31 + c.codePointAt(0)!) >>> 0;
  return TINTS[h % TINTS.length];
}
