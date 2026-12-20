// The scroll state of a virtualized list: how much of it is in view, and so
// which rows to draw. Every row has the same height.

import { rowRange, type RowRange } from './virtual';

/** Read anew on every change, so each may be a getter on reactive state. */
interface View {
  readonly total: number;
  readonly rowHeight: number;
  /** Spare rows drawn on each side, so a quick scroll does not show a gap. */
  readonly overscan: number;
}

interface Hooks {
  /** Called before watching starts, and on every resize before measuring. */
  resized?: () => void;
  /** Called after every measure. */
  measured?: () => void;
}

export function virtualScroll(view: View) {
  let scrolled = $state.raw(0);
  let viewport = $state.raw(0);
  const range = $derived(
    rowRange({
      scrolled,
      viewport,
      rowHeight: view.rowHeight,
      total: view.total,
      overscan: view.overscan,
    }),
  );

  function measure(scroller: HTMLElement, list: HTMLElement) {
    scrolled = scroller.getBoundingClientRect().top - list.getBoundingClientRect().top;
    viewport = scroller.clientHeight;
  }

  return {
    /** The rows in view, plus the overscan. */
    get range(): RowRange {
      return range;
    },
    /** For a caller that has just scrolled by hand. */
    measure,
    /**
     * Measures on every scroll and resize of `scroller`, until the returned call.
     * `list` is asked for each time, and may not be there yet.
     */
    follow(
      scroller: HTMLElement,
      list: () => HTMLElement | undefined,
      { resized, measured }: Hooks = {},
    ): () => void {
      const onscroll = () => {
        const element = list();
        if (!element) return;
        measure(scroller, element);
        measured?.();
      };
      resized?.();
      scroller.addEventListener('scroll', onscroll, { passive: true });
      // Also measures once as soon as it starts watching.
      const resizes = new ResizeObserver(() => {
        resized?.();
        onscroll();
      });
      resizes.observe(scroller);

      return () => {
        scroller.removeEventListener('scroll', onscroll);
        resizes.disconnect();
      };
    },
  };
}
