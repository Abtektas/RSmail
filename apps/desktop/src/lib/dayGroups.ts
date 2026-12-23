import { strings } from './strings';

/** What the list shows, top to bottom: a heading, or the mail at `index`. */
export type Item = { kind: 'day'; label: string } | { kind: 'mail'; index: number };

/**
 * Headings between mails that are sorted newest first: Today, Yesterday, the
 * last seven days, then one for each month. `at[i]` is the place of mail `i`.
 */
export function groupByDay(dates: number[], now: Date): { items: Item[]; at: number[] } {
  const day = (back: number) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - back).getTime() / 1000;
  const near = [
    { from: day(0), label: strings.today },
    { from: day(1), label: strings.yesterday },
    { from: day(6), label: strings.lastDays },
  ];
  const items: Item[] = [];
  const at: number[] = [];
  /** Where the current group begins; an older mail starts a new one. */
  let from = Infinity;
  dates.forEach((date, index) => {
    if (date < from) {
      const group = near.find((g) => date >= g.from) ?? month(date, now);
      from = group.from;
      items.push({ kind: 'day', label: group.label });
    }
    at.push(items.length);
    items.push({ kind: 'mail', index });
  });
  return { items, at };
}

function month(unix: number, now: Date) {
  const d = new Date(unix * 1000);
  const name = strings.months[d.getMonth()];
  return {
    from: new Date(d.getFullYear(), d.getMonth(), 1).getTime() / 1000,
    label: d.getFullYear() === now.getFullYear() ? name : `${name} ${d.getFullYear()}`,
  };
}
