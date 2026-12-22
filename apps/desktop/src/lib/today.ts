import { readable } from 'svelte/store';

const dayStart = () => new Date().setHours(0, 0, 0, 0);

/**
 * Local midnight of the current day, for dates such as "Yesterday". Events
 * keep the data fresh while the window is hidden, but the day can turn with no
 * event at all. Subscribers hear only of a new day, so nothing else moves.
 */
export const today = readable(dayStart(), (set) => {
  const check = () => set(dayStart());
  check();
  // The timer covers a window left open over midnight.
  const timer = setInterval(check, 30_000);
  document.addEventListener('visibilitychange', check);
  window.addEventListener('focus', check);
  return () => {
    clearInterval(timer);
    document.removeEventListener('visibilitychange', check);
    window.removeEventListener('focus', check);
  };
});
