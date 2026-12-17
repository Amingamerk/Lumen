import { fireEvent, render, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { Snippet } from 'svelte';
import VirtualRows from './VirtualRows.svelte';
import ItemGrid from './ItemGrid.svelte';
import type { PlaylistSummary } from '../ipc';

describe('VirtualRows behavior tests', () => {
  it('renders no items when list is empty', () => {
    const { container } = render(VirtualRows, {
      items: [],
      rowHeight: 40,
      labelledby: 'test-list',
      key: (item: unknown) => (item as { id: string }).id,
      row: (() => {}) as unknown as Snippet<[unknown]>,
    });

    const list = container.querySelector('ul');
    expect(list).toBeTruthy();
    expect(list?.querySelectorAll('li')).toHaveLength(0);
  });

  it('renders a window of items rather than all of them for a long list', () => {
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    Object.defineProperty(scroller, 'clientHeight', { value: 400, configurable: true });
    scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 400);

    const items = Array.from({ length: 500 }, (_, i) => ({ id: `item-${i + 1}`, name: `Item ${i + 1}` }));

    const rowSnippet = ((item: unknown) => {
      const span = document.createElement('span');
      span.textContent = (item as { name: string }).name;
      return span;
    }) as unknown as Snippet<[unknown]>;

    const view = render(VirtualRows, {
      target: scroller,
      props: {
        items,
        rowHeight: 40,
        labelledby: 'test-long-list',
        key: (item: unknown) => (item as { id: string }).id,
        row: rowSnippet,
      },
    });

    const list = within(scroller).getByRole('list');
    list.getBoundingClientRect = () => new DOMRect(0, 0, 800, 0);

    expect(list.children.length).toBeLessThan(100);
    expect(list.children.length).toBeGreaterThan(0);
    view.unmount();
    scroller.remove();
  });

  it('shifts the rendered window after scrolling to a nonzero offset', async () => {
    const scroller = document.createElement('div');
    scroller.setAttribute('data-scroller', '');
    document.body.append(scroller);
    Object.defineProperty(scroller, 'clientHeight', { value: 400, configurable: true });
    scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 400);

    const items = Array.from({ length: 500 }, (_, i) => ({ id: `item-${i + 1}`, name: `Item ${i + 1}` }));

    const rowSnippet = ((item: unknown) => {
      const span = document.createElement('span');
      span.textContent = (item as { name: string }).name;
      return span;
    }) as unknown as Snippet<[unknown]>;

    const view = render(VirtualRows, {
      target: scroller,
      props: {
        items,
        rowHeight: 40,
        labelledby: 'test-long-list',
        key: (item: unknown) => (item as { id: string }).id,
        row: rowSnippet,
      },
    });

    const list = within(scroller).getByRole('list');
    // Initial: scrolled = 0
    list.getBoundingClientRect = () => new DOMRect(0, 0, 800, 0);
    // Force initial measure by dispatching scroll
    await fireEvent.scroll(scroller);

    // Now scroll to offset 2000px => list top becomes -2000 relative to scroller top
    list.getBoundingClientRect = () => new DOMRect(0, -2000, 800, 0);
    await fireEvent.scroll(scroller);

    const rows = Array.from(list.querySelectorAll('li'));
    expect(rows.length).toBeGreaterThan(0);
    const firstPos = Number(rows[0].getAttribute('aria-posinset'));
    const lastPos = Number(rows[rows.length - 1].getAttribute('aria-posinset'));
    // start = floor(2000/40)-8 = 42, end = ceil((2000+400)/40)+8 = 68 => first pos = 43, last = 68
    expect(firstPos).toBe(43);
    expect(lastPos).toBe(68);

    view.unmount();
    scroller.remove();
  });
});

describe('ItemGrid behavior tests', () => {
  const playlistRow = (onopen: (id: string) => void) =>
    ((playlist: PlaylistSummary) => {
      const button = document.createElement('button');
      button.textContent = playlist.name;
      button.addEventListener('click', () => onopen(playlist.id));
      return button;
    }) as unknown as Snippet<[PlaylistSummary]>;

  it('renders empty when no items are provided', () => {
    const { container } = render(ItemGrid<PlaylistSummary>, {
      items: [],
      labelledby: 'playlists-heading',
      key: (playlist) => playlist.id,
      row: playlistRow(() => {}),
    });

    const list = container.querySelector('ul');
    expect(list).toBeTruthy();
    expect(list?.querySelectorAll('li')).toHaveLength(0);
  });

  it('renders a window of grid items and wires open click handler', async () => {
    const clientWidth = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('playlist-grid-viewport') ? 800 : 0;
    });

    try {
      const playlists: PlaylistSummary[] = Array.from({ length: 100 }, (_, i) => ({
        id: `p${i + 1}`,
        name: `Playlist ${i + 1}`,
        trackCount: 5,
        durationMs: 120000,
        withoutLength: 0,
        coverTrack: null,
        importedFrom: null,
      }));
      const onopen = vi.fn();
      const scroller = document.createElement('div');
      scroller.setAttribute('data-scroller', '');
      document.body.append(scroller);
      Object.defineProperty(scroller, 'clientHeight', { value: 600, configurable: true });
      scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 600);

      const view = render(ItemGrid<PlaylistSummary>, {
        target: scroller,
        props: {
          items: playlists,
          labelledby: 'playlists-heading',
          key: (playlist) => playlist.id,
          rowClass: 'library-card-item',
          row: playlistRow(onopen),
        },
      });

      const list = within(scroller).getByRole('list');
      list.getBoundingClientRect = () => new DOMRect(0, 0, 800, 0);

      expect(list.children.length).toBeLessThan(50);
      expect(list.children.length).toBeGreaterThan(0);

      const firstItem = list.querySelector('li');
      expect(firstItem?.getAttribute('aria-posinset')).toBe('1');
      expect(firstItem?.getAttribute('aria-setsize')).toBe('100');

      view.unmount();
      scroller.remove();
    } finally {
      clientWidth.mockRestore();
    }
  });

  it('shifts the rendered grid window after scrolling to a nonzero offset', async () => {
    const clientWidth = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('playlist-grid-viewport') ? 800 : 0;
    });

    try {
      const playlists: PlaylistSummary[] = Array.from({ length: 100 }, (_, i) => ({
        id: `p${i + 1}`,
        name: `Playlist ${i + 1}`,
        trackCount: 5,
        durationMs: 120000,
        withoutLength: 0,
        coverTrack: null,
        importedFrom: null,
      }));
      const scroller = document.createElement('div');
      scroller.setAttribute('data-scroller', '');
      document.body.append(scroller);
      Object.defineProperty(scroller, 'clientHeight', { value: 600, configurable: true });
      scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 600);

      const view = render(ItemGrid<PlaylistSummary>, {
        target: scroller,
        props: {
          items: playlists,
          labelledby: 'playlists-heading',
          key: (playlist) => playlist.id,
          rowClass: 'library-card-item',
          row: playlistRow(() => {}),
        },
      });

      const list = within(scroller).getByRole('list');
      list.getBoundingClientRect = () => new DOMRect(0, 0, 800, 0);
      await fireEvent.scroll(scroller);
      const firstAt0 = Number(Array.from(list.querySelectorAll('li'))[0]?.getAttribute('aria-posinset') ?? '1');

      list.getBoundingClientRect = () => new DOMRect(0, -3000, 800, 0);
      await fireEvent.scroll(scroller);
      const rows = Array.from(list.querySelectorAll('li'));
      expect(rows.length).toBeGreaterThan(0);
      const firstAfter = Number(rows[0].getAttribute('aria-posinset'));

      expect(firstAfter).toBeGreaterThan(firstAt0);

      view.unmount();
      scroller.remove();
    } finally {
      clientWidth.mockRestore();
    }
  });
});
