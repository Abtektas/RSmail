import { get } from 'svelte/store';
import { vi } from 'vitest';
import { api } from './api';
import { custom, keySigns, loadCustom } from './custom';

afterEach(() => vi.restoreAllMocks());

test('keys_are_shown_as_macos_writes_them', () => {
  expect(keySigns('cmd+ctrl+shift+1')).toBe('⌃⇧⌘1');
  expect(keySigns('cmd+shift+u', true)).toBe('Ctrl+Shift+U');
  expect(keySigns('cmd+ctrl+k', true)).toBe('Ctrl+Alt+K');
});

test('the_theme_is_applied_and_taken_back', async () => {
  const style = document.documentElement.style;
  vi.spyOn(api, 'userCommands').mockResolvedValue([[], ['command 1: bad']]);
  const theme = vi.spyOn(api, 'userTheme').mockResolvedValue({
    light: [{ name: 'acc', value: '#112233' }],
    dark: [{ name: 'acc', value: '#ffffff' }],
    sizes: [{ name: 'list-width', value: '420px' }],
  });
  await loadCustom();
  expect(style.getPropertyValue('--acc')).toBe('#112233');
  expect(style.getPropertyValue('--list-width')).toBe('420px');

  theme.mockRejectedValue(['[light] "acc": no']);
  await loadCustom();
  expect(style.getPropertyValue('--acc')).toBe('');
  expect(style.getPropertyValue('--list-width')).toBe('');
  expect(get(custom).problems).toEqual(['command 1: bad', 'theme.toml: [light] "acc": no']);
});
