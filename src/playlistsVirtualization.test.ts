import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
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

async function openAppWithPlaylists() {
  const bridge = manyPlaylists();
  render(App, { props: appStores(bridge) });
  await sidebar().findByRole('link', { name: 'Playlist 1, playlist' });
  return bridge;
}

describe('playlist virtualization', () => {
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
    scroller.scrollTop = 200 * 40;
    await fireEvent.scroll(scroller);

    await waitFor(() => {
      const target = within(playlistList).getByRole('link', { name: 'Playlist 200, playlist' });
      expect(target.parentElement?.getAttribute('aria-posinset')).toBe('200');
      expect(target.parentElement?.getAttribute('aria-setsize')).toBe('500');
    });
    expect(within(playlistList).queryByRole('link', { name: 'Playlist 1, playlist' })).toBeNull();
    expect(playlistList.children.length).toBeLessThan(30);

    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    const firstCard = await main().findByRole('link', { name: /^Playlist 1,/ });
    await fireEvent.click(firstCard);

    await waitFor(() => {
      expect(within(playlistList).getByRole('link', { name: 'Playlist 1, playlist' }).getAttribute('aria-current')).toBe(
        'page',
      );
    });
  });

  it('keeps the Library grid window bounded and updates it when scrolled', async () => {
    await openAppWithPlaylists();
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

    const playlistList = await main().findByRole('list', { name: 'Playlists' });
    expect(playlistList.children.length).toBeLessThan(30);
    const first = within(playlistList).getByRole('link', { name: /^Playlist 1,/ });
    expect(first.parentElement?.getAttribute('aria-posinset')).toBe('1');
    expect(first.parentElement?.getAttribute('aria-setsize')).toBe('500');
    expect(within(playlistList).queryByRole('link', { name: /^Playlist 500,/ })).toBeNull();

    const scroller = screen.getByRole('main').querySelector<HTMLElement>('[data-scroller]');
    const firstRow = playlistList.firstElementChild;
    if (!scroller) throw new Error('The Library playlist scroller was not rendered');
    if (!(firstRow instanceof HTMLElement)) throw new Error('The first virtual row was not rendered');
    const rowHeight = Number.parseFloat(firstRow.style.height);
    expect(rowHeight).toBeGreaterThan(0);
    setViewport(scroller, playlistList, 500, () => 50 - scroller.scrollTop);
    scroller.scrollTop = 200 * rowHeight;
    await fireEvent.scroll(scroller);

    await waitFor(() => {
      const target = within(playlistList).getByRole('link', { name: /^Playlist 200,/ });
      expect(target.parentElement?.getAttribute('aria-posinset')).toBe('200');
      expect(target.parentElement?.getAttribute('aria-setsize')).toBe('500');
    });
    expect(within(playlistList).queryByRole('link', { name: /^Playlist 1,/ })).toBeNull();
    expect(playlistList.children.length).toBeLessThan(30);
  });
});
