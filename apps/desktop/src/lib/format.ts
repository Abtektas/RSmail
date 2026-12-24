import type { Sender } from './api';
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

const dayStart = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();

/** List dates: today `09:05`, `Yesterday`, this year `9 Dec`, older `9 Dec 2025`. */
export function formatListDate(unix: number, now: Date): string {
  const d = new Date(unix * 1000);
  const today = dayStart(now);
  const day = dayStart(d);
  if (day === today) {
    return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  }
  const yesterday = dayStart(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1));
  if (day === yesterday) return 'Yesterday';
  const short = `${d.getDate()} ${MONTHS[d.getMonth()]}`;
  return d.getFullYear() === now.getFullYear() ? short : `${short} ${d.getFullYear()}`;
}

/** The date in a list row: its heading already says today or yesterday, so those show the time. */
export function formatRowDate(unix: number, now: Date): string {
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1).getTime();
  const d = new Date(unix * 1000);
  return d.getTime() >= yesterday ? formatListDate(unix, d) : formatListDate(unix, now);
}

/** Full date for the thread view header. */
export function formatFullDate(unix: number): string {
  const d = new Date(unix * 1000);
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()}, ${hm}`;
}

/** Display names of a comma-separated recipient list; quoted commas are kept. */
export function senderNames(list: string): string {
  const names: string[] = [];
  let cur = '';
  let quoted = false;
  let angle = false;
  const flush = () => {
    const a = cur.trim();
    cur = '';
    if (!a) return;
    // No regular expression: a long run of spaces makes it try for seconds.
    const at = a.endsWith('>') ? a.indexOf('<', a.lastIndexOf('>', a.length - 2) + 1) : -1;
    const name = (at < 0 ? a : a.slice(0, at)).trim().replace(/^"(.*)"$/, '$1').trim();
    names.push(name || (at < 0 ? a : a.slice(at + 1, -1).trim()));
  };
  for (const ch of list) {
    if (ch === '"' && !angle) quoted = !quoted;
    else if (ch === '<' && !quoted) angle = true;
    else if (ch === '>' && !quoted) angle = false;
    if (ch === ',' && !quoted && !angle) flush();
    else cur += ch;
  }
  flush();
  return names.join(', ');
}

/** Display name, else the address, else the `From:` text as sent. */
export function senderName(s: Sender): string {
  return s.name || s.address || s.raw;
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

const EXECUTABLE = /\.(app|pkg|mpkg|command|sh|dmg|tool|terminal|workflow|scpt|jar|webloc|inetloc|fileloc|url)$/i;

/** Files that can run code, or open a link nobody saw: warn first. */
export function isExecutable(name: string): boolean {
  return EXECUTABLE.test(name.trim());
}
