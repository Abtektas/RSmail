import { tick } from 'svelte';

/** The key goes to a text field or the compose editor, not to a shortcut. */
export function typingIn(t: EventTarget | null): boolean {
  return (
    t instanceof HTMLInputElement ||
    t instanceof HTMLTextAreaElement ||
    (t instanceof HTMLElement && t.isContentEditable === true)
  );
}

/** The key belongs to an open menu, dialog, composer or the reading pane, not to the list beside it. */
export function inOverlay(t: EventTarget | null): boolean {
  return t instanceof Element && t.closest('[role="menu"], [role="dialog"], [role="alertdialog"], .reading') !== null;
}

/** Enter presses the focused button, unless that is a row of the list itself (`.open`). */
export function onOwnButton(t: EventTarget | null): boolean {
  return t instanceof Element && t.closest('button:not(.open), a') !== null;
}

/** Focus on a row or its action buttons goes along when the keys move the selection; focus elsewhere stays. */
export async function focusSelected(list: HTMLElement | null) {
  const had = document.activeElement;
  if (!list?.contains(had) || !had?.closest('.open, .acts')) return;
  await tick();
  list.querySelector<HTMLElement>('.open[aria-current]')?.focus({ preventScroll: true });
}
