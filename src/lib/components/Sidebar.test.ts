import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import type { PlaylistSummary, Route } from '../ipc';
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
}

function open({
  playlists = [summary('night-shift', 'Night shift')],
  route = { view: 'home' },
}: Options = {}) {
  const onnavigate = vi.fn();
  const oncreate = vi.fn();
  const view = render(Sidebar, {
    playlists,
    route,
    onnavigate,
    oncreate,
    account: null,
    youtube: null,
    onsignin: vi.fn(),
    ondisconnect: vi.fn(),
    onresume: vi.fn(),
    soundcloud: null,
    onsoundcloudlogin: vi.fn(),
    onsoundclouddisconnect: vi.fn(),
    onsoundcloudcheck: vi.fn(),
    onsoundcloudresume: vi.fn(),
    spotifyPlayback: null,
    onplaybackconnect: vi.fn(),
    onplaybackdisconnect: vi.fn(),
  });
  const nav = () => screen.getByRole('navigation', { name: 'Main' });
  const link = (name: string) => within(nav()).getByRole('link', { name });
  return { view, onnavigate, oncreate, nav, link };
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
    expect(link('Search').getAttribute('aria-current')).toBeNull();
    expect(link('Library').getAttribute('aria-current')).toBeNull();
  });

  it('counts a hit page as Search being open', () => {
    const { link } = open({ route: { view: 'hit', id: 'hit-1' } });

    expect(link('Search').getAttribute('aria-current')).toBe('page');
    expect(link('Home').getAttribute('aria-current')).toBeNull();
  });

  it('navigates when a destination is clicked', async () => {
    const { onnavigate, link } = open();

    await fireEvent.click(link('Search'));
    await fireEvent.click(link('Library'));

    expect(onnavigate.mock.calls).toEqual([[{ view: 'search' }], [{ view: 'library' }]]);
  });

  it('opens Settings and marks it when it is open', async () => {
    const { onnavigate, link } = open({ route: { view: 'settings' } });

    expect(link('Settings').getAttribute('aria-current')).toBe('page');
    expect(link('Home').getAttribute('aria-current')).toBeNull();

    await fireEvent.click(link('Settings'));

    expect(onnavigate.mock.calls).toEqual([[{ view: 'settings' }]]);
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
});
