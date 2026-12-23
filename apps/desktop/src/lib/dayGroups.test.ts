import { groupByDay } from './dayGroups';
import { strings } from './strings';

const now = new Date(2026, 11, 23, 14, 0);
const at = (y: number, m: number, d: number, h = 12) => new Date(y, m - 1, d, h).getTime() / 1000;
const labels = (dates: number[]) => groupByDay(dates, now).items.flatMap((i) => (i.kind === 'day' ? [i.label] : []));

test('one_heading_for_each_group', () => {
  const dates = [
    at(2026, 12, 23, 13),
    at(2026, 12, 23, 0),
    at(2026, 12, 22, 23),
    at(2026, 12, 21),
    at(2026, 12, 17, 0),
    at(2026, 12, 16, 23),
    at(2026, 11, 30),
    at(2025, 11, 2),
  ];
  expect(labels(dates)).toEqual([
    strings.today,
    strings.yesterday,
    strings.lastDays,
    'December',
    'November',
    'November 2025',
  ]);
});

test('at_points_to_the_mail_after_its_heading', () => {
  const { items, at: places } = groupByDay([at(2026, 12, 23), at(2026, 12, 22), at(2026, 12, 22, 1)], now);
  expect(places).toEqual([1, 3, 4]);
  expect(places.map((p) => items[p])).toEqual([0, 1, 2].map((index) => ({ kind: 'mail', index })));
});

test('a_date_in_the_future_counts_as_today', () => {
  expect(labels([at(2026, 12, 25)])).toEqual([strings.today]);
  expect(groupByDay([], now).items).toEqual([]);
});
