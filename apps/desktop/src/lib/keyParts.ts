/** A piece of a summary: a name, a fact (date, time, amount) or plain text. */
export interface Part {
  text: string;
  kind: 'name' | 'fact' | null;
}

const NUMBER = String.raw`[$€£₺]?\d(?:[\d.,:/-]*\d)?(?:\p{L}+|\s?(?:%|€|₺|kr|TL|am|pm)(?![\p{L}\p{N}]))?`;
const NAME = String.raw`\p{Lu}[\p{L}\p{N}]*(?:[.&'’-][\p{L}\p{N}]+)*`;
/** Names and numbers with only a space between them count as one: "25 March 2026". */
const KEY = new RegExp(String.raw`(?<![\p{L}\p{N}])(?:${NUMBER}|${NAME})(?: (?:${NUMBER}|${NAME}))*`, 'gu');
/** Words that open a sentence with a capital but are no part of a name. */
const ARTICLE = /^(?:The|A|An|Den|Det|De|En|Et|Der|Die|Das|Ein|Eine|Bir|Bu)(?: |$)/u;

/**
 * Splits a summary so that its names and facts can stand out. It goes by
 * capitals and digits only, so it needs no language. `sender` is the name or address of
 * who wrote the mail: a single word that opens a sentence counts only if it
 * is in there.
 */
export function keyParts(text: string, sender = ''): Part[] {
  const parts: Part[] = [];
  const plain = (s: string) => s && parts.push({ text: s, kind: null });
  const senderWords = new Set(sender.toLowerCase().match(/[\p{L}\p{N}]+/gu));
  let end = 0;
  for (const found of text.matchAll(KEY)) {
    let [key, at] = [found[0], found.index];
    if (/(?:^|[.!?:]\s+)["“(]?$/u.test(text.slice(0, at))) {
      // Also the word before a date: "Meeting 3 May".
      const article = (ARTICLE.exec(key) ?? /^\p{L}+ (?=\d+ \p{L})/u.exec(key))?.[0] ?? '';
      [key, at] = [key.slice(article.length), at + article.length];
      const word = key.toLowerCase().match(/^[\p{L}\p{N}]+/u)?.[0] ?? '';
      if (!/[ \d]/.test(key) && !article && !senderWords.has(word)) continue;
    }
    if (key.length < 2 && !/\d/.test(key)) continue;
    plain(text.slice(end, at));
    parts.push({ text: key, kind: /\d/.test(key) ? 'fact' : 'name' });
    end = at + key.length;
  }
  plain(text.slice(end));
  // Where every noun has a capital, as in German, names would be everywhere.
  const names = parts.filter((p) => p.kind === 'name').reduce((n, p) => n + p.text.length, 0);
  return names * 5 > text.length * 2 ? parts.map((p) => (p.kind === 'name' ? { ...p, kind: null } : p)) : parts;
}
