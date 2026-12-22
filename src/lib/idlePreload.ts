/** Waits for the frame on its way to be painted and the window to have nothing to do. */
function whenIdle(run: () => void): () => void {
  if (typeof requestIdleCallback !== 'function') {
    const timer = setTimeout(run, 200);
    return () => clearTimeout(timer);
  }
  let idle: number | undefined;
  const frame = requestAnimationFrame(() => {
    idle = requestIdleCallback(run);
  });
  return () => {
    cancelAnimationFrame(frame);
    if (idle !== undefined) cancelIdleCallback(idle);
  };
}

/**
 * Runs `loads` one at a time, each once the window is idle. A load handles its own
 * failure. Returns a function that stops before the next one.
 */
export function preloadWhenIdle(loads: (() => Promise<unknown>)[]): () => void {
  let stopped = false;
  let cancel = () => {};
  const next = (index: number) => {
    if (stopped || index >= loads.length) return;
    cancel = whenIdle(() => void loads[index]().then(() => next(index + 1)));
  };
  next(0);
  return () => {
    stopped = true;
    cancel();
  };
}
