import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import type { Snippet } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import type { PlaylistSummary, TrackRow } from '../ipc';
import { trackList } from '../stores/trackWindow.svelte';
import ItemGrid from './ItemGrid.svelte';
import TrackTable from './TrackTable.svelte';
import VirtualRows from './VirtualRows.svelte';

const TOTAL = 10_000;
const ROW_HEIGHT = 56;
const VIEWPORT_HEIGHT = 560; // 10 rows visible; + 2 * 8 overscan = max 27 rows
const MAX_SCROLL = TOTAL * ROW_HEIGHT - VIEWPORT_HEIGHT;

// Few jumps, as each long one builds every row again. Uneven steps: some keep part of
// the rows in view and some replace them all, forwards and back, on and between row edges.
const SCROLL_OFFSETS = [
  0, // first: the range is clipped at the top
  37,
  180,
  505,
  1_300,
  9_001,
  61_234,
  140_777,
  MAX_SCROLL / 2, // middle
  MAX_SCROLL / 2 + 123,
  MAX_SCROLL / 2 + 851,
  200_003, // back up
  333_333,
  418_919,
  497_001,
  MAX_SCROLL - 5_000,
  MAX_SCROLL - 1_111,
  MAX_SCROLL - 400,
  MAX_SCROLL - 23,
  MAX_SCROLL, // last: the range is clipped at the bottom
];

function makeTrack(index: number, addedAt?: number): TrackRow {
  return {
    id: `t-${index}`,
    title: `Track ${index + 1}`,
    artists: ['Artist'],
    album: 'Album',
    durationMs: 180_000,
    hasArt: false,
    sources: [{ source: 'youtube', badge: 'YT' }],
    ...(addedAt !== undefined ? { addedAt } : {}),
  };
}

function trackResizeObservers() {
  const Original = globalThis.ResizeObserver;
  let active = 0;
  const callbacks = new Set<ResizeObserverCallback>();

  class TrackingResizeObserver implements ResizeObserver {
    readonly #cb: ResizeObserverCallback;
    #connected = false;
    constructor(cb: ResizeObserverCallback) {
      this.#cb = cb;
    }
    observe() {
      if (!this.#connected) {
        this.#connected = true;
        active += 1;
        callbacks.add(this.#cb);
      }
      this.#cb([], this);
    }
    unobserve() {}
    disconnect() {
      if (this.#connected) {
        this.#connected = false;
        active -= 1;
        callbacks.delete(this.#cb);
      }
    }
  }

  globalThis.ResizeObserver = TrackingResizeObserver;
  return {
    activeCount: () => active,
    triggerAll: () => {
      for (const cb of [...callbacks]) cb([], {} as ResizeObserver);
    },
    restore: () => {
      globalThis.ResizeObserver = Original;
    },
  };
}

describe('VirtualRows & TrackTable stress', () => {
  it('caps DOM rows across scroll offsets in a 10,000-row VirtualRows and cleans up listeners', async () => {
    const observers = trackResizeObservers();
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    Object.defineProperty(scroller, 'clientHeight', { value: VIEWPORT_HEIGHT, configurable: true });
    scroller.getBoundingClientRect = () => new DOMRect(0, 0, 900, VIEWPORT_HEIGHT);

    const addSpy = vi.spyOn(scroller, 'addEventListener');
    const removeSpy = vi.spyOn(scroller, 'removeEventListener');

    const rowSnippet = ((index: number) => {
      const span = document.createElement('span');
      span.textContent = `Row ${index}`;
      return span;
    }) as unknown as Snippet<[number]>;

    try {
      const view = render(VirtualRows<number>, {
        target: scroller,
        props: {
          count: TOTAL,
          rowHeight: ROW_HEIGHT,
          labelledby: 'stress-list',
          row: rowSnippet,
        },
      });

      const list = within(scroller).getByRole('list');

      for (const offset of SCROLL_OFFSETS) {
        list.getBoundingClientRect = () => new DOMRect(0, -offset, 900, TOTAL * ROW_HEIGHT);
        await fireEvent.scroll(scroller);
        expect(list.querySelectorAll('li').length).toBeLessThanOrEqual(40);
      }

      expect(observers.activeCount()).toBeGreaterThan(0);
      view.unmount();

      expect(observers.activeCount()).toBe(0);
      const scrollAdds = addSpy.mock.calls.filter(([type]) => type === 'scroll').length;
      const scrollRemoves = removeSpy.mock.calls.filter(([type]) => type === 'scroll').length;
      expect(scrollRemoves).toBe(scrollAdds);
    } finally {
      observers.restore();
      scroller.remove();
    }
  });

  it('bounds ItemGrid DOM nodes across breakpoints (450px -> 1400px) for 10,000 items', async () => {
    const observers = trackResizeObservers();
    let currentWidth = 450;
    const widthSpy = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(
      function (this: HTMLElement) {
        return this.classList.contains('playlist-grid-viewport') ? currentWidth : 0;
      },
    );

    const items: PlaylistSummary[] = Array.from({ length: TOTAL }, (_, i) => ({
      id: `p-${i}`,
      name: `Playlist ${i}`,
      trackCount: 10,
      durationMs: 600_000,
      withoutLength: 0,
      coverTrack: null,
      importedFrom: null,
    }));

    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    Object.defineProperty(scroller, 'clientHeight', { value: 600, configurable: true });
    scroller.getBoundingClientRect = () => new DOMRect(0, 0, currentWidth, 600);

    const rowSnippet = ((item: PlaylistSummary) => {
      const div = document.createElement('div');
      div.textContent = item.name;
      return div;
    }) as unknown as Snippet<[PlaylistSummary]>;

    try {
      const view = render(ItemGrid<PlaylistSummary>, {
        target: scroller,
        props: {
          items,
          labelledby: 'grid-heading',
          key: (item) => item.id,
          row: rowSnippet,
        },
      });

      const list = within(scroller).getByRole('list');
      const breakpoints = [450, 640, 820, 1024, 1280, 1400];

      for (const width of breakpoints) {
        currentWidth = width;
        observers.triggerAll();
        for (const offset of [0, 25_000, 100_000]) {
          list.getBoundingClientRect = () => new DOMRect(0, -offset, width, 500_000);
          await fireEvent.scroll(scroller);
          // Even at 1400px (~8 columns), visible + 2*overscan rows stays tightly bounded.
          expect(list.querySelectorAll('li').length).toBeLessThanOrEqual(200);
        }
      }

      view.unmount();
      expect(observers.activeCount()).toBe(0);
    } finally {
      widthSpy.mockRestore();
      observers.restore();
      scroller.remove();
    }
  });

  it('caps 10k-row TrackTable DOM nodes, resets datesSeen on dated/undated swap, and cleans up', async () => {
    const observers = trackResizeObservers();
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    Object.defineProperty(scroller, 'clientHeight', { value: VIEWPORT_HEIGHT, configurable: true });
    scroller.getBoundingClientRect = () => new DOMRect(0, 0, 1000, VIEWPORT_HEIGHT);

    const addSpy = vi.spyOn(scroller, 'addEventListener');
    const removeSpy = vi.spyOn(scroller, 'removeEventListener');

    const datedRows = Array.from({ length: TOTAL }, (_, i) =>
      makeTrack(i, Date.UTC(2026, 0, 1) + i * 1000),
    );
    const undatedRows = Array.from({ length: TOTAL }, (_, i) => makeTrack(i));

    try {
      const view = render(TrackTable, {
        target: scroller,
        props: {
          tracks: trackList(datedRows),
          labelledby: 'tracks-heading',
          onplay: () => {},
        },
      });

      const body = within(scroller).getAllByRole('rowgroup')[1];

      await waitFor(() => {
        expect(within(scroller).queryByRole('columnheader', { name: 'Date added' })).toBeTruthy();
      });

      for (const offset of SCROLL_OFFSETS) {
        body.getBoundingClientRect = () => new DOMRect(0, -offset, 1000, TOTAL * ROW_HEIGHT);
        await fireEvent.scroll(scroller);
        const dataRows = scroller.querySelectorAll('[data-track-row]');
        expect(dataRows.length).toBeLessThanOrEqual(40);
      }

      // Swap to an undated playlist: Date added column must reset and disappear.
      await view.rerender({
        tracks: trackList(undatedRows),
        labelledby: 'tracks-heading',
        onplay: () => {},
      });

      await waitFor(() => {
        expect(within(scroller).queryByRole('columnheader', { name: 'Date added' })).toBeNull();
      });

      view.unmount();
      expect(observers.activeCount()).toBe(0);
      const scrollAdds = addSpy.mock.calls.filter(([type]) => type === 'scroll').length;
      const scrollRemoves = removeSpy.mock.calls.filter(([type]) => type === 'scroll').length;
      expect(scrollRemoves).toBe(scrollAdds);
    } finally {
      observers.restore();
      scroller.remove();
    }
  }, 15_000);
});
