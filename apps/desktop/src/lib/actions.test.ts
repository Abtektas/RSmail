import { scopeOf, type View } from './api';

test('scopeOf_maps_views_to_folders', () => {
  const cases: [View, string][] = [
    ['spam', 'spam'],
    ['trash', 'trash'],
    ['primary', 'mail'],
    ['promotions', 'mail'],
    ['sent', 'mail'],
    ['all', 'mail'],
  ];
  for (const [view, scope] of cases) expect(scopeOf(view)).toBe(scope);
});
