import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './lib/testing/app';
import { appStores, fakeBridge, spotifyImport, spotifyPlayback, soundcloudStatus, showSearch, titled } from './lib/testing';

async function openApp(bridge = fakeBridge()) {
  const view = render(App, { props: appStores(bridge) });
  // Home cards name playlists too, so wait for the sidebar's own link.
  await screen.findByRole('link', { name: 'Night shift, playlist' });
  return { ...view, bridge };
}

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const pageTitle = () => screen.getByRole('heading', { level: 1 }).textContent?.trim();

describe('app shell', () => {
  it('shows the brand, the three destinations and the player frame', async () => {
    await openApp();

    // The wordmark sits in the top bar, left of back and forward, not in the sidebar.
    const banner = within(screen.getByRole('banner'));
    expect(banner.getByRole('img', { name: 'Lumen' })).toBeTruthy();
    expect(sidebar().queryByRole('img', { name: 'Lumen' })).toBeNull();
    // The wordmark is the name; no text repeats it beside the image.
    expect(banner.queryByText('Lumen')).toBeNull();
    for (const name of ['Home', 'Library']) {
      expect(sidebar().getByRole('link', { name })).toBeTruthy();
    }
    // Search lives in the top bar only.
    expect(sidebar().queryByRole('link', { name: 'Search' })).toBeNull();
    expect(within(screen.getByRole('banner')).getByRole('search')).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Player' })).toBeTruthy();
    expect(screen.getByRole('main')).toBeTruthy();
  });

  it('keeps the account controls out of the sidebar', async () => {
    const bridge = fakeBridge();
    bridge.accountStatus = 'connected';
    await openApp(bridge);
    await waitFor(() => expect(bridge.calls).toContain('getSpotifyPlayback'));

    for (const name of ['YouTube Music', 'SoundCloud', 'Spotify playback']) {
      expect(sidebar().queryByRole('region', { name })).toBeNull();
    }
    expect(sidebar().queryByRole('button', { name: /sign in|connect|disconnect/i })).toBeNull();
  });

  it('lists the playlists from Rust', async () => {
    const bridge = fakeBridge();
    bridge.lists.push({ id: 'p2', name: 'Tunnel mixes', entries: [] });

    render(App, { props: appStores(bridge) });

    for (const name of ['Night shift', 'Tunnel mixes']) {
      expect(await sidebar().findByRole('link', { name: `${name}, playlist` })).toBeTruthy();
    }
  });

  it('says so when there are no playlists yet', async () => {
    const bridge = fakeBridge();
    bridge.lists = [];

    render(App, { props: appStores(bridge) });

    expect(await sidebar().findByText('No playlists yet')).toBeTruthy();
  });

  it('welcomes a new listener and opens Settings from the welcome card', async () => {
    const bridge = fakeBridge();
    bridge.lists = [];
    render(App, { props: appStores(bridge) });

    expect(await screen.findByRole('heading', { name: 'Welcome to Lumen' })).toBeTruthy();
    expect(screen.getByText(/one library and queue across YouTube Music, SoundCloud and Spotify/i)).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Connect a service' }));

    expect(bridge.requested.at(-1)).toEqual({ view: 'settings' });
  });

  it('replaces the welcome card when a service connects', async () => {
    const bridge = fakeBridge();
    bridge.lists = [];
    render(App, { props: appStores(bridge) });

    expect(await screen.findByRole('heading', { name: 'Welcome to Lumen' })).toBeTruthy();

    bridge.emitAccount('connected');

    expect(await screen.findByRole('heading', { name: 'Nothing to play yet' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Welcome to Lumen' })).toBeNull();
  });

  it.each([
    ['YouTube Music', (bridge: ReturnType<typeof fakeBridge>) => (bridge.accountStatus = 'connected')],
    ['SoundCloud', (bridge: ReturnType<typeof fakeBridge>) => (bridge.soundcloud = soundcloudStatus({ account: 'connected' }))],
    ['Spotify import', (bridge: ReturnType<typeof fakeBridge>) => (bridge.spotify = spotifyImport({ state: 'done', signInKept: true }))],
    ['stopped Spotify import', (bridge: ReturnType<typeof fakeBridge>) => (bridge.spotify = spotifyImport({ state: 'stopped' }))],
    ['expired Spotify import', (bridge: ReturnType<typeof fakeBridge>) => (bridge.spotify = spotifyImport({ state: 'expired' }))],
    ['Spotify playback', (bridge: ReturnType<typeof fakeBridge>) => (bridge.spotifyPlayback = spotifyPlayback({ connected: true }))],
  ])('keeps the existing empty state when %s is set up', async (_service, connect) => {
    const bridge = fakeBridge();
    bridge.lists = [];
    connect(bridge);
    render(App, { props: appStores(bridge) });

    expect(await screen.findByRole('heading', { name: 'Nothing to play yet' })).toBeTruthy();
    expect(screen.queryByRole('heading', { name: 'Welcome to Lumen' })).toBeNull();
  });

  it('asks Rust to switch view and shows what Rust reports', async () => {
    const { bridge } = await openApp();
    expect(pageTitle()).toMatch(titled('Home'));

    await showSearch();
    await waitFor(() => expect(pageTitle()).toBe('Search'));
    // The sidebar has no Search entry to mark.
    expect(screen.queryAllByRole('link', { current: 'page' })).toHaveLength(0);

    for (const name of ['Library', 'Home']) {
      await fireEvent.click(sidebar().getByRole('link', { name }));

      await waitFor(() => expect(pageTitle()).toMatch(titled(name)));
      expect(sidebar().getByRole('link', { name }).getAttribute('aria-current')).toBe('page');
      expect(screen.getAllByRole('link', { current: 'page' })).toHaveLength(1);
    }
    expect(bridge.requested).toEqual([{ view: 'search' }, { view: 'library' }, { view: 'home' }]);
  });

  it('opens a playlist frame', async () => {
    const { bridge } = await openApp();

    await fireEvent.click(sidebar().getByRole('link', { name: /night shift/i }));

    await waitFor(() => expect(pageTitle()).toBe('Night shift'));
    expect(bridge.requested).toEqual([{ view: 'playlist', id: 'night-shift' }]);
    expect(screen.getByRole('main').textContent).toContain('2 songs');
  });

  it('never uses an HTML audio element', async () => {
    const { container } = await openApp();

    expect(container.querySelector('audio, video')).toBeNull();
  });

  it('says what went wrong when Rust rejects a request', async () => {
    const { bridge } = await openApp();
    bridge.failNavigate = 'could not notify the window';

    await showSearch();

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('could not notify the window');
    expect(alert.textContent).toContain('Try again');
  });

  it('explains a failed start instead of showing an empty window', async () => {
    const bridge = fakeBridge();
    bridge.failSnapshot = new Error('ipc unavailable');

    render(App, { props: appStores(bridge) });

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('ipc unavailable');
    expect(alert.textContent).toContain('Restart Lumen');
  });

  it('stops listening when the window content goes away', async () => {
    const { bridge, unmount } = await openApp();

    unmount();

    await waitFor(() => expect(bridge.listeners + bridge.playlistListeners).toBe(0));
  });
});

describe('window controls', () => {
  it('are on the normal window and not on the mini player', async () => {
    const { bridge } = await openApp();
    expect(screen.getByRole('button', { name: 'Minimize' })).toBeTruthy();
    bridge.emitMiniPlayer(true);
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Minimize' })).toBeNull());
  });
});

describe('going back', () => {
  const chip = (name: string) => screen.getByRole<HTMLInputElement>('radio', { name });

  it('shows the Library filter and view as they were left', async () => {
    await openApp();
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    await fireEvent.click(await screen.findByRole('radio', { name: 'Playlists' }));
    await fireEvent.click(screen.getByRole('button', { name: /library as a list/ }));
    await fireEvent.click(sidebar().getByRole('link', { name: 'Home' }));
    await waitFor(() => expect(screen.queryByRole('radio', { name: 'Playlists' })).toBeNull());

    await fireEvent.click(screen.getByRole('button', { name: 'Go back' }));

    await screen.findByRole('radio', { name: 'Playlists' });
    expect(chip('Playlists').checked).toBe(true);
    expect(screen.getByRole('button', { name: /library as a grid/ })).toBeTruthy();

    // Opened anew, the Library is as it starts.
    await fireEvent.click(sidebar().getByRole('link', { name: 'Home' }));
    await waitFor(() => expect(screen.queryByRole('radio', { name: 'Playlists' })).toBeNull());
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    await screen.findByRole('radio', { name: 'All' });
    expect(chip('All').checked).toBe(true);
  });
});
