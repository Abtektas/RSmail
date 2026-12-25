import { get, writable } from 'svelte/store';
import { api, type NewVersion } from './api';

const DAY_MS = 24 * 60 * 60 * 1000;

/** A newer version; `null` when none is known. */
export const newVersion = writable<NewVersion | null>(null);
/** The version whose banner was put away. Settings still offers it. */
export const later = writable<string | null>(null);
/** `null`: no update runs. */
export const updating = writable<{ percent: number | null } | null>(null);

/** Rejects with a sentence. */
export async function lookForUpdate() {
  newVersion.set(await api.newVersion());
}

/** Looks now and once a day, if the user wants that. Gives the function that stops it. */
export function lookDaily(): () => void {
  const look = async () => {
    const [settings, mac] = await api.settings();
    if (settings.lookForUpdates && mac.updates && !get(updating)) await lookForUpdate();
  };
  // There may be no internet; the next one is tomorrow.
  const quiet = () => void look().catch(() => {});
  quiet();
  const timer = setInterval(quiet, DAY_MS);
  return () => clearInterval(timer);
}

/** Installs `found` and restarts, or shows its page. Rejects with a sentence. */
export async function update(found: NewVersion) {
  if (!found.installs) return api.openLink(found.page);
  if (get(updating)) return;
  updating.set({ percent: null });
  try {
    await api.installUpdate();
    // It quits now, so the button does not come back.
  } catch (e) {
    updating.set(null);
    throw e;
  }
}
