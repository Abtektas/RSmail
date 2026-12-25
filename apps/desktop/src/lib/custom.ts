import { writable } from 'svelte/store';
import { api, type Token, type UserCommand } from './api';
import { linux } from './platform';

/** The user's own commands, and what is wrong with their files (docs/customising.md). */
export const custom = writable<{ commands: UserCommand[]; problems: string[] }>({ commands: [], problems: [] });

const dark = window.matchMedia?.('(prefers-color-scheme: dark)');
let theme: { light: Token[]; dark: Token[]; sizes: Token[] } = { light: [], dark: [], sizes: [] };
let painted: string[] = [];

function paint() {
  const style = document.documentElement.style;
  painted.forEach((name) => style.removeProperty(name));
  const tokens = [...(dark?.matches ? theme.dark : theme.light), ...theme.sizes];
  painted = tokens.map((t) => `--${t.name}`);
  tokens.forEach((t) => style.setProperty(`--${t.name}`, t.value));
}

dark?.addEventListener('change', paint);

/** Reads `commands.toml` and `theme.toml` anew, so an edit needs no restart. */
export async function loadCustom() {
  const problems: string[] = [];
  const [commands, wrong] = await api.userCommands().catch(() => [[], []] as [UserCommand[], string[]]);
  problems.push(...wrong);
  try {
    theme = await api.userTheme();
  } catch (e) {
    // One mistake refuses the whole file.
    theme = { light: [], dark: [], sizes: [] };
    if (Array.isArray(e)) problems.push(...e.map((p) => `theme.toml: ${p}`));
  }
  paint();
  custom.set({ commands, problems });
}

const SIGNS: Record<string, string> = { cmd: '⌘', ctrl: '⌃', shift: '⇧' };

/** `cmd+shift+u` as the system writes it: ⇧⌘U, or Ctrl+Shift+U on Linux (`custom/menu.rs`). */
export function keySigns(key: string, onLinux = linux): string {
  const parts = key.split('+');
  const last = parts.pop() ?? '';
  if (onLinux) {
    const names = { cmd: 'Ctrl+', ctrl: 'Alt+', shift: 'Shift+' };
    return Object.entries(names).map(([p, name]) => (parts.includes(p) ? name : '')).join('') + last.toUpperCase();
  }
  return ['ctrl', 'shift', 'cmd'].filter((p) => parts.includes(p)).map((p) => SIGNS[p]).join('') + last.toUpperCase();
}
