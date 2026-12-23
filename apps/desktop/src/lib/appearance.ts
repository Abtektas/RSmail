import { writable } from 'svelte/store';
import { api, type Appearance } from './api';

/** Rust applies the theme and the text size itself; the window reads only the row density. */
export const appearance = writable<Appearance>({ theme: 'system', density: 'comfortable', textSize: 'normal' });

export async function loadAppearance() {
  const saved = await api.appearance().catch(() => null);
  if (saved) appearance.set(saved);
}
