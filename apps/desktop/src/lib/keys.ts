/** The key goes to a text field or the compose editor, not to a shortcut. */
export function typingIn(t: EventTarget | null): boolean {
  return (
    t instanceof HTMLInputElement ||
    t instanceof HTMLTextAreaElement ||
    (t instanceof HTMLElement && t.isContentEditable === true)
  );
}
