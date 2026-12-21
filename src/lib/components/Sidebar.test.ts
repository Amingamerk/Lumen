import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { LibraryArtist, PlaylistSummary, Route } from '../ipc';
import type { LikedCounts } from '../libraryItems';
import Sidebar from './Sidebar.svelte';

function summary(
  id: string,
  name: string,
  importedFrom: PlaylistSummary['importedFrom'] = null,
): PlaylistSummary {
  return { id, name, trackCount: 2, durationMs: 300_000, withoutLength: 0, coverTrack: null, importedFrom };
}

interface Options {
  playlists?: PlaylistSummary[] | null;
  route?: Route;
  liked?: Partial<LikedCounts>;
  artists?: LibraryArtist[] | null;
}

function open({
  playlists = [summary('night-shift', 'Night shift')],
  route = { view: 'home' },
  liked = {},
  artists = null,
}: Options = {}) {
  const onnavigate = vi.fn();
  const oncreate = vi.fn();
  const onwantartists = vi.fn();
  const onartist = vi.fn();
  const onliked = vi.fn();
  const view = render(Sidebar, {
    playlists,
    route,
    onnavigate,
    oncreate,
    liked: { lumen: 0, spotify: 0, soundcloud: 0, youtube: 0, ...liked },
    artists,
    onwantartists,
    onartist,
    onliked,
  });
  const nav = () => screen.getByRole('navigation', { name: 'Main' });
  const link = (name: string) => within(nav()).getByRole('link', { name });
  const press = (name: string) => fireEvent.click(within(nav()).getByRole('button', { name }));
  const rows = () =>
    within(nav())
      .queryAllByRole('listitem')
      .flatMap((item) => {
        const row = item.querySelector('.library-item');
        return row ? [row.getAttribute('aria-label')] : [];
      });
  return {
    view,
    onnavigate,
    oncreate,
    onwantartists,
    onartist,
    onliked,
    nav,
    link,
    press,
    rows,
  };
}

function formOf(box: HTMLElement): HTMLFormElement {
  const form = box.closest('form');
  if (!form) throw new Error('the name box is not in a form');
  return form;
}

describe('Sidebar', () => {
  it('names the destinations and marks the open page', () => {
    const { link } = open();

    expect(link('Home').getAttribute('aria-current')).toBe('page');
    expect(link('Library').getAttribute('aria-current')).toBeNull();
  });

  it('has no Search link, and marks nothing on Search or a page one of its hits opened', () => {
    const { nav } = open({ route: { view: 'hit', id: 'hit-1' } });

    expect(within(nav()).queryByRole('link', { name: 'Search' })).toBeNull();
    expect(within(nav()).queryAllByRole('link', { current: 'page' })).toHaveLength(0);
  });

  it('navigates when a destination is clicked', async () => {
    const { onnavigate, link } = open();

    await fireEvent.click(link('Library'));
    await fireEvent.click(link('Home'));

    expect(onnavigate.mock.calls).toEqual([[{ view: 'library' }], [{ view: 'home' }]]);
  });

  it('has no Settings link: the gear in the top bar opens it', () => {
    open({ route: { view: 'settings' } });

    expect(screen.queryByRole('link', { name: 'Settings' })).toBeNull();
  });

  it('lists playlists with their import source and opens one', async () => {
    const { onnavigate, link } = open({
      playlists: [
        summary('chill', 'Chill', 'spotify'),
        summary('night-shift', 'Night shift'),
      ],
    });

    expect(link('Chill, playlist from Spotify')).toBeTruthy();
    expect(link('Night shift, playlist')).toBeTruthy();

    await fireEvent.click(link('Chill, playlist from Spotify'));

    expect(onnavigate).toHaveBeenCalledWith({ view: 'playlist', id: 'chill' });
  });

  it('says under each name what it is, with its source or how long it is', () => {
    const { link } = open({
      playlists: [summary('chill', 'Chill', 'spotify'), summary('night-shift', 'Night shift')],
    });

    expect(link('Chill, playlist from Spotify').textContent).toContain('Playlist · Spotify');
    expect(link('Night shift, playlist').textContent).toContain('Playlist · 2 songs');
  });

  it('asks for each cover through lumen://art, never from a service', () => {
    const { nav } = open({
      playlists: [{ ...summary('night-shift', 'Night shift'), coverTrack: 'track-1' }],
    });

    const picture = nav().querySelector('.library-item img');
    expect(picture?.getAttribute('src')).toContain('lumen');
    expect(picture?.getAttribute('src')).toContain('track-1');
  });

  it('puts the lists of liked songs first, and opens the tab that holds one', async () => {
    const { rows, link, onliked } = open({ liked: { lumen: 3, spotify: 1 } });

    expect(rows()).toEqual([
      'Liked songs, 3 songs',
      'Spotify liked songs, 1 song',
      'Night shift, playlist',
    ]);

    await fireEvent.click(link('Spotify liked songs, 1 song'));

    expect(onliked).toHaveBeenCalledWith('spotify');
  });

  it('narrows the list to playlists or liked songs, and back', async () => {
    const { rows, press } = open({ liked: { lumen: 3 } });

    await press('Playlists');
    expect(rows()).toEqual(['Night shift, playlist']);

    await press('Liked songs');
    expect(rows()).toEqual(['Liked songs, 3 songs']);

    await press('Liked songs');
    expect(rows()).toEqual(['Liked songs, 3 songs', 'Night shift, playlist']);
  });

  it('offers only the sources something comes from, and filters by one', async () => {
    const { nav, rows, press } = open({
      playlists: [summary('chill', 'Chill', 'spotify'), summary('night-shift', 'Night shift')],
    });
    expect(within(nav()).queryByRole('button', { name: 'SoundCloud' })).toBeNull();

    await press('Spotify');

    expect(rows()).toEqual(['Chill, playlist from Spotify']);
  });

  it('asks for the artists only once they are on show, and searches for one', async () => {
    const { press, onwantartists, onartist, rows } = open({
      artists: [
        {
          name: 'Mira Sol',
          trackCount: 2,
          coverTrack: null,
          sources: ['youtube'],
        },
      ],
    });
    expect(onwantartists).not.toHaveBeenCalled();

    await press('Artists');

    expect(onwantartists).toHaveBeenCalled();
    expect(rows()).toEqual(['Mira Sol, artist']);
    await press('Mira Sol, artist');
    expect(onartist).toHaveBeenCalledWith('Mira Sol');
  });

  it('searches the list by name', async () => {
    const { nav, press, rows } = open({
      playlists: [summary('chill', 'Chill'), summary('night-shift', 'Night shift')],
    });

    await press('Search your library');
    const box = within(nav()).getByRole('textbox', { name: 'Name in your library' });
    await fireEvent.input(box, { target: { value: 'NIGHT' } });
    expect(rows()).toEqual(['Night shift, playlist']);

    await fireEvent.input(box, { target: { value: 'nothing' } });
    expect(within(nav()).getByText('Nothing matches')).toBeTruthy();

    await fireEvent.keyDown(box, { key: 'Escape' });
    expect(rows()).toHaveLength(2);
  });

  it('sorts by name from the sort menu', async () => {
    const { rows, press } = open({
      playlists: [summary('b', 'Beta'), summary('a', 'Alpha')],
    });
    expect(rows()).toEqual(['Beta, playlist', 'Alpha, playlist']);

    await press('Sort: Date added');
    await fireEvent.click(screen.getByRole('menuitem', { name: 'A to Z' }));

    expect(rows()).toEqual(['Alpha, playlist', 'Beta, playlist']);
  });

  it('has no collapse button and no icon rail', () => {
    const { nav } = open();

    expect(within(nav()).queryByRole('button', { name: /collapse|expand/i })).toBeNull();
    expect(nav().hasAttribute('data-rail')).toBe(false);
    expect(within(nav()).getByRole('button', { name: 'Artists' })).toBeTruthy();
  });

  it('marks the open playlist as the current page', () => {
    const { link } = open({ route: { view: 'playlist', id: 'night-shift' } });

    expect(link('Night shift, playlist').getAttribute('aria-current')).toBe('page');
    expect(link('Home').getAttribute('aria-current')).toBeNull();
  });

  it('says there are no playlists yet when Rust says the list is empty', () => {
    const { nav } = open({ playlists: [] });

    expect(within(nav()).getByText('No playlists yet')).toBeTruthy();
  });

  it('says nothing of playlists while Rust has not answered', () => {
    const { nav } = open({ playlists: null });

    expect(within(nav()).queryByText('No playlists yet')).toBeNull();
    expect(within(nav()).queryByRole('link', { name: /Night shift/ })).toBeNull();
  });

  it('makes a playlist from the typed name and closes the box', async () => {
    const { oncreate } = open();

    await fireEvent.click(screen.getByRole('button', { name: 'New playlist' }));
    const box = screen.getByRole<HTMLInputElement>('textbox', {
      name: 'Name of the new playlist',
    });
    await waitFor(() => expect(document.activeElement).toBe(box));

    await fireEvent.input(box, { target: { value: 'Evening' } });
    await fireEvent.submit(formOf(box));

    expect(oncreate).toHaveBeenCalledWith('Evening');
    await waitFor(() =>
      expect(
        screen.queryByRole('textbox', { name: 'Name of the new playlist' }),
      ).toBeNull(),
    );
    expect(screen.getByRole('button', { name: 'New playlist' })).toBeTruthy();
  });

  it('makes no playlist from a blank name', async () => {
    const { oncreate } = open();

    await fireEvent.click(screen.getByRole('button', { name: 'New playlist' }));
    const box = screen.getByRole('textbox', { name: 'Name of the new playlist' });

    await fireEvent.input(box, { target: { value: '   ' } });
    await fireEvent.submit(formOf(box));

    expect(oncreate).not.toHaveBeenCalled();
    expect(screen.getByRole('textbox', { name: 'Name of the new playlist' })).toBeTruthy();
  });

  it('closes the naming box on Escape without making a playlist', async () => {
    const { oncreate } = open();

    await fireEvent.click(screen.getByRole('button', { name: 'New playlist' }));
    const box = screen.getByRole('textbox', { name: 'Name of the new playlist' });
    await fireEvent.input(box, { target: { value: 'Draft' } });

    await fireEvent.keyDown(box, { key: 'Escape' });

    expect(oncreate).not.toHaveBeenCalled();
    expect(screen.queryByRole('textbox', { name: 'Name of the new playlist' })).toBeNull();
    expect(screen.getByRole('button', { name: 'New playlist' })).toBeTruthy();
  });

  it('offers Rename, Hide and Delete on a local playlist menu', async () => {
    const onhide = vi.fn();
    const onrename = vi.fn();
    const ondelete = vi.fn();
    render(Sidebar, {
      playlists: [summary('night-shift', 'Night shift')],
      route: { view: 'home' },
      onnavigate: vi.fn(),
      oncreate: vi.fn(),
      liked: { lumen: 0, spotify: 0, soundcloud: 0, youtube: 0 },
      artists: null,
      onwantartists: vi.fn(),
      onartist: vi.fn(),
      onliked: vi.fn(),
      onhide,
      onrename,
      ondelete,
    });
    const row = () => within(screen.getByRole('navigation', { name: 'Main' })).getByRole('link', { name: /Night shift/ });

    await fireEvent.contextMenu(row());
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Rename' }));
    expect(onrename).toHaveBeenCalledWith('night-shift');

    await fireEvent.contextMenu(row());
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Delete playlist' }));
    expect(ondelete).toHaveBeenCalledWith('night-shift');
    expect(onhide).not.toHaveBeenCalled();
  });

  it('offers no Delete on an imported playlist menu', async () => {
    const ondelete = vi.fn();
    render(Sidebar, {
      playlists: [summary('road-trip', 'Road trip', 'spotify')],
      route: { view: 'home' },
      onnavigate: vi.fn(),
      oncreate: vi.fn(),
      liked: { lumen: 0, spotify: 0, soundcloud: 0, youtube: 0 },
      artists: null,
      onwantartists: vi.fn(),
      onartist: vi.fn(),
      onliked: vi.fn(),
      onhide: vi.fn(),
      onrename: vi.fn(),
      ondelete,
    });

    await fireEvent.contextMenu(
      within(screen.getByRole('navigation', { name: 'Main' })).getByRole('link', { name: /Road trip/ }),
    );

    expect(screen.getByRole('menuitem', { name: 'Hide playlist' })).toBeTruthy();
    expect(screen.queryByRole('menuitem', { name: 'Delete playlist' })).toBeNull();
    expect(ondelete).not.toHaveBeenCalled();
  });
});
