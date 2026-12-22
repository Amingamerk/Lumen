import { fireEvent, render, screen } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Route } from '../ipc';
import { KEPT_PLACES } from '../pageMemory';
import MainFrame from './MainFrame.svelte';

function body(text = 'Page body') {
  return createRawSnippet(() => ({ render: () => `<p>${text}</p>` }));
}

function open(view: Route['view'] | undefined, pageKey: string | undefined = view) {
  return render(MainFrame, { view, pageKey, entry: 0, children: body() });
}

function scroller(container: HTMLElement): HTMLElement {
  const found = container.querySelector<HTMLElement>('[data-scroller]');
  if (!found) throw new Error('the page has no scroller');
  return found;
}

describe('MainFrame', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('shows the page inside a main landmark that can take the focus', () => {
    const { container } = open('home');
    const main = screen.getByRole('main');

    expect(main.contains(screen.getByText('Page body'))).toBe(true);
    expect(main.getAttribute('data-view')).toBe('home');
    expect(scroller(container)).toBeTruthy();

    main.focus();

    expect(document.activeElement).toBe(main);
    expect(main.tabIndex).toBe(-1);
  });

  it('marks no view before one is known and still shows the page', () => {
    open(undefined);
    const main = screen.getByRole('main');

    expect(main.getAttribute('data-view')).toBeNull();
    expect(screen.getByText('Page body')).toBeTruthy();
  });

  it('starts each page at the top', async () => {
    const { container, rerender } = open('home', 'home');
    const first = scroller(container);
    first.scrollTop = 240;

    await rerender({ view: 'library', pageKey: 'library', entry: 1, children: body() });

    // The scroller stays; only the page is new.
    expect(scroller(container)).toBe(first);
    expect(first.scrollTop).toBe(0);
    expect(screen.getByText('Page body')).toBeTruthy();
  });

  /** Shows the history entry `entry`; two entries here are two playlists. */
  const show = (rerender: (props: object) => Promise<void>, entry: number, covered = false) =>
    rerender({ view: 'playlist', pageKey: `playlist/${entry}`, entry, covered, children: body() });

  /** A scroller that, like a real one, cannot go past its content, `room` pixels. */
  function clamped(element: HTMLElement, room: { value: number }) {
    let top = 0;
    Object.defineProperty(element, 'scrollTop', {
      get: () => Math.min(top, room.value),
      set: (next: number) => (top = Math.min(next, room.value)),
    });
  }

  /** Lets the test say the content changed size, as jsdom has no layout. */
  function resizes() {
    const callbacks = new Set<() => void>();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(readonly callback: () => void) {}
        observe() {
          callbacks.add(this.callback);
        }
        disconnect() {
          callbacks.delete(this.callback);
        }
      },
    );
    return () => callbacks.forEach((callback) => callback());
  }

  it('puts a place from the history back where it was, each entry its own', async () => {
    const { container, rerender } = open('playlist', 'playlist/0');
    const page = scroller(container);
    page.scrollTop = 240;
    await show(rerender, 1);
    expect(page.scrollTop).toBe(0);
    page.scrollTop = 90;

    await show(rerender, 0);
    expect(page.scrollTop).toBe(240);
    await show(rerender, 1);
    expect(page.scrollTop).toBe(90);
  });

  it('waits for a page to grow tall enough', async () => {
    const grow = resizes();
    const { container, rerender } = open('playlist', 'playlist/0');
    const page = scroller(container);
    const room = { value: 1000 };
    clamped(page, room);
    page.scrollTop = 600;
    await show(rerender, 1);

    room.value = 100;
    await show(rerender, 0);
    expect(page.scrollTop).toBe(100);
    room.value = 1000;
    grow();
    expect(page.scrollTop).toBe(600);
  });

  it('stops waiting once the user takes over', async () => {
    const grow = resizes();
    const { container, rerender } = open('playlist', 'playlist/0');
    const page = scroller(container);
    const room = { value: 1000 };
    clamped(page, room);
    page.scrollTop = 600;
    await show(rerender, 1);
    room.value = 100;
    await show(rerender, 0);

    await fireEvent.wheel(page);
    room.value = 1000;
    grow();

    expect(page.scrollTop).toBe(100);
  });

  it('lets go of a restoring under way when it is taken down', async () => {
    const disconnect = vi.fn();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        disconnect = disconnect;
      },
    );
    const { container, rerender, unmount } = open('playlist', 'playlist/0');
    const page = scroller(container);
    const room = { value: 1000 };
    clamped(page, room);
    page.scrollTop = 600;
    await show(rerender, 1);
    room.value = 100;
    await show(rerender, 0);
    const removed = vi.spyOn(window, 'removeEventListener');
    expect(disconnect).not.toHaveBeenCalled();

    unmount();

    expect(disconnect).toHaveBeenCalledOnce();
    expect(removed.mock.calls.map(([name]) => name)).toEqual(
      expect.arrayContaining(['wheel', 'pointerdown', 'keydown']),
    );
    removed.mockRestore();
  });

  it('keeps the place while something covers the page', async () => {
    const { container, rerender } = open('playlist', 'playlist/0');
    const page = scroller(container);
    page.scrollTop = 240;

    await show(rerender, 0, true);
    page.scrollTop = 0;
    await show(rerender, 0);
    expect(page.scrollTop).toBe(240);

    // Leaving from under the cover keeps the page's place, not the cover's.
    await show(rerender, 0, true);
    page.scrollTop = 30;
    await show(rerender, 1, true);
    await show(rerender, 1);
    await show(rerender, 0);
    expect(page.scrollTop).toBe(240);
  });

  it('forgets the oldest places past a limit', async () => {
    const { container, rerender } = open('playlist', 'playlist/0');
    const page = scroller(container);
    for (let entry = 0; entry <= KEPT_PLACES; entry += 1) {
      if (entry > 0) await show(rerender, entry);
      page.scrollTop = entry + 1;
    }
    // Leaving the newest keeps it too, which drops the oldest.
    await show(rerender, 1);
    expect(page.scrollTop).toBe(2);
    await show(rerender, 0);
    expect(page.scrollTop).toBe(0);
  });

  it('glows on Home, Discover and Library only, with one persistent beam', async () => {
    const { container, rerender } = open('home');
    const beam = container.querySelector('.beam');
    expect(beam).toBeTruthy();

    for (const view of ['discover', 'library'] as const) {
      await rerender({ view, pageKey: view, children: body() });
      expect(container.querySelector('.beam')).toBe(beam);
    }

    await rerender({ view: 'settings', pageKey: 'settings', children: body() });

    expect(container.querySelector('.beam')).toBeNull();
  });
});
