/** Runs only the last of several quick calls: holding an arrow key opens one mail, not every mail it passes. */
export function soon(ms = 150) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const cancel = () => clearTimeout(timer);
  return {
    run(f: () => void) {
      cancel();
      timer = setTimeout(f, ms);
    },
    cancel,
  };
}
