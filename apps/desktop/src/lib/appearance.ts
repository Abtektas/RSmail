import { writable } from 'svelte/store';
import { api, type Appearance } from './api';

/** Rust applies the theme and the text size itself; the window reads the row density and the mail width. */
export const appearance = writable<Appearance>({ theme: 'system', density: 'comfortable', textSize: 'normal', mailWidth: 'comfortable' });

export async function loadAppearance() {
  const saved = await api.settings().catch(() => null);
  if (saved) appearance.set(saved[0].appearance);
}
