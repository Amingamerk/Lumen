import { fireEvent, render, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { Snippet } from 'svelte';
import VirtualRows from './VirtualRows.svelte';
import VirtualPlaylistGrid from './VirtualPlaylistGrid.svelte';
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
});

describe('VirtualPlaylistGrid behavior tests', () => {
  it('renders empty when no playlists are provided', () => {
    const { container } = render(VirtualPlaylistGrid, {
      playlists: [],
      labelledby: 'playlists-heading',
      onopen: () => {},
    });

    const list = container.querySelector('ul');
    expect(list).toBeTruthy();
    expect(list?.querySelectorAll('li')).toHaveLength(0);
  });

  it('renders a window of playlist cards and wires open click handler', async () => {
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
        coverTrack: null,
        importedFrom: null,
      }));
      const onopen = vi.fn();
      const scroller = document.createElement('div');
      scroller.setAttribute('data-scroller', '');
      document.body.append(scroller);
      Object.defineProperty(scroller, 'clientHeight', { value: 600, configurable: true });
      scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, 600);

      const view = render(VirtualPlaylistGrid, {
        target: scroller,
        props: {
          playlists,
          labelledby: 'playlists-heading',
          onopen,
        },
      });

      const list = within(scroller).getByRole('list');
      list.getBoundingClientRect = () => new DOMRect(0, 0, 800, 0);

      expect(list.children.length).toBeLessThan(50);
      expect(list.children.length).toBeGreaterThan(0);

      const card = list.querySelector('a') ?? list.querySelector('button');
      if (card) {
        await fireEvent.click(card);
        expect(onopen).toHaveBeenCalled();
      }

      view.unmount();
      scroller.remove();
    } finally {
      clientWidth.mockRestore();
    }
  });
});
