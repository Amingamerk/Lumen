/** Long enough for a page to load what it lists; after that it stays where it is. */
const GIVE_UP_MS = 3000;
/** The user taking over ends the restoring. */
const TAKES_OVER = ['wheel', 'pointerdown', 'keydown'] as const;

/**
 * Scrolls `scroller` to `top` as soon as `content` is tall enough, which lazy
 * pages and lists are only after a while. Returns the call that gives up, and
 * calls `done` once nothing is left to do.
 */
export function restoreScroll(
  scroller: HTMLElement,
  content: HTMLElement,
  top: number,
  done: () => void,
): () => void {
  let over = false;
  const stop = () => {
    if (over) return;
    over = true;
    resizes.disconnect();
    clearTimeout(timer);
    for (const type of TAKES_OVER) window.removeEventListener(type, stop, true);
    done();
  };
  const scroll = () => {
    if (over) return;
    scroller.scrollTop = top;
    // A zoomed window may land a fraction of a pixel short.
    if (scroller.scrollTop >= top - 1) stop();
  };
  const resizes = new ResizeObserver(scroll);
  resizes.observe(content);
  const timer = setTimeout(stop, GIVE_UP_MS);
  for (const type of TAKES_OVER) window.addEventListener(type, stop, true);
  // Once the new page is drawn.
  queueMicrotask(scroll);
  return stop;
}
