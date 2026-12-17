import { readFileSync } from 'node:fs';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import { appStores, fakeBridge } from './lib/testing';

function manyPlaylists() {
  const bridge = fakeBridge();
  bridge.lists = Array.from({ length: 500 }, (_, index) => ({
    id: `playlist-${index + 1}`,
    name: `Playlist ${index + 1}`,
    entries: [],
  }));
  return bridge;
}

function setViewport(scroller: HTMLElement, list: HTMLElement, height: number, listTop: () => number) {
  Object.defineProperty(scroller, 'clientHeight', { configurable: true, value: height });
  scroller.getBoundingClientRect = () => new DOMRect(0, 0, 800, height);
  list.getBoundingClientRect = () => new DOMRect(0, listTop(), 800, 0);
}

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));

const appCss = readFileSync('src/app.css', 'utf8');

async function openAppWithPlaylists() {
  const bridge = manyPlaylists();
  render(App, { props: appStores(bridge) });
  await sidebar().findByRole('link', { name: 'Playlist 1, playlist' });
  return bridge;
}

describe('playlist virtualization', () => {
  it('removes the generic divider from virtualized playlist and library card rows', () => {
    const dividerRule = /\.vrow\s*\{[^}]*border-bottom:\s*1px solid var\(--color-edge\);[^}]*\}/;
    const playlistReset =
      /\.vlist\.card-grid\s*>\s*\.vrow,\s*\.vlist\s+\.library-card-item,\s*\.vlist\s+\.playlist-nav-row\s*\{\s*border-bottom:\s*0;\s*\}/;
    const dividerAt = appCss.search(dividerRule);
    const resetAt = appCss.search(playlistReset);

    expect(dividerAt).toBeGreaterThanOrEqual(0);
    expect(resetAt).toBeGreaterThan(dividerAt);
  });

  it('keeps the sidebar window bounded and updates it when scrolled', async () => {
    await openAppWithPlaylists();

    const playlistList = sidebar().getByRole('list', { name: 'Playlists' });
    expect(playlistList.children.length).toBeLessThan(30);
    const first = within(playlistList).getByRole('link', { name: 'Playlist 1, playlist' });
    expect(first.parentElement?.getAttribute('aria-posinset')).toBe('1');
    expect(first.parentElement?.getAttribute('aria-setsize')).toBe('500');
    expect(within(playlistList).queryByRole('link', { name: 'Playlist 500, playlist' })).toBeNull();

    const scroller = screen
      .getByRole('navigation', { name: 'Main' })
      .querySelector<HTMLElement>('.playlist-nav');
    if (!scroller) throw new Error('The sidebar playlist scroller was not rendered');
    setViewport(scroller, playlistList, 160, () => 40 - scroller.scrollTop);
    scroller.scrollTop = 200 * 52;
    await fireEvent.scroll(scroller);

    await waitFor(() => {
      const target = within(playlistList).getByRole('link', { name: 'Playlist 200, playlist' });
      expect(target.closest('li')?.getAttribute('aria-posinset')).toBe('200');
      expect(target.closest('li')?.getAttribute('aria-setsize')).toBe('500');
    });
    expect(within(playlistList).queryByRole('link', { name: 'Playlist 1, playlist' })).toBeNull();
    expect(playlistList.children.length).toBeLessThan(30);

    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    const firstCard = await main().findByRole('link', { name: /^Playlist 500,/ });
    await fireEvent.click(firstCard);

    await waitFor(() => {
      expect(within(playlistList).getByRole('link', { name: 'Playlist 500, playlist' }).getAttribute('aria-current')).toBe(
        'page',
      );
    });
  });

  it('keeps the Library grid window bounded and updates it when scrolled', async () => {
    const clientWidth = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('playlist-grid-viewport') ? 800 : 0;
    });

    try {
      await openAppWithPlaylists();
      await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

      const playlistList = await main().findByRole('list', { name: 'Playlists' });
      expect(playlistList.children.length).toBeLessThan(80);
      const first = within(playlistList).getByRole('link', { name: /^Playlist 500,/ });
      const firstRow = first.closest('li');
      expect(firstRow?.getAttribute('aria-posinset')).toBe('1');
      expect(firstRow?.getAttribute('aria-setsize')).toBe('500');
      expect(within(playlistList).queryByRole('link', { name: /^Playlist 1,/ })).toBeNull();

      const secondRow = playlistList.children[1];
      const thirdRow = playlistList.children[2];
      const fifthRow = playlistList.children[4];
      if (
        !(secondRow instanceof HTMLElement) ||
        !(thirdRow instanceof HTMLElement) ||
        !(fifthRow instanceof HTMLElement)
      ) {
        throw new Error('The multi-column virtual rows were not rendered');
      }
      expect(secondRow.getAttribute('aria-posinset')).toBe('2');
      expect(secondRow.style.left).toContain('25%');
      expect(secondRow.style.left).toContain('2px');
      expect(secondRow.style.width).toContain('25%');
      expect(secondRow.style.width).toContain('6px');
      expect(thirdRow.getAttribute('aria-posinset')).toBe('3');
      expect(thirdRow.style.left).toContain('50%');
      expect(fifthRow.getAttribute('aria-posinset')).toBe('5');
      expect(fifthRow.style.transform).not.toBe('translateY(0px)');

      const scroller = screen.getByRole('main').querySelector<HTMLElement>('[data-scroller]');
      if (!scroller) throw new Error('The Library playlist scroller was not rendered');
      const rowHeight = Number.parseFloat((playlistList.firstElementChild as HTMLElement).style.height);
      expect(rowHeight).toBeGreaterThan(0);
      setViewport(scroller, playlistList, 500, () => 50 - scroller.scrollTop);
      scroller.scrollTop = Math.floor((200 - 1) / 4) * rowHeight;
      await fireEvent.scroll(scroller);

      await waitFor(() => {
        const target = within(playlistList).getByRole('link', { name: /^Playlist 301,/ });
        expect(target.closest('li')?.getAttribute('aria-posinset')).toBe('200');
        expect(target.closest('li')?.getAttribute('aria-setsize')).toBe('500');
      });
      expect(within(playlistList).queryByRole('link', { name: /^Playlist 500,/ })).toBeNull();
      expect(playlistList.children.length).toBeLessThan(80);
    } finally {
      clientWidth.mockRestore();
    }
  });
});
