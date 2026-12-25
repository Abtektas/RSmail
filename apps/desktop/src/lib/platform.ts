/** Whether this window is on Linux: WebKitGTK names it, and so does a browser there. */
export function isLinux(agent: string): boolean {
  return /\bLinux\b/.test(agent) && !/\bAndroid\b/.test(agent);
}

export const linux = isLinux(navigator.userAgent);

/** The key that starts a shortcut of the app: Cmd on a Mac, Ctrl on Linux. */
export const command = (e: KeyboardEvent, onLinux = linux) => (onLinux ? e.ctrlKey && !e.metaKey : e.metaKey);
