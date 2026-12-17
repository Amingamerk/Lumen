import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { appStores, fakeBridge, searchView, soundcloudStatus, spotifyPlayback } from '../lib/testing';
import Search from './Search.svelte';

function open() {
  const bridge = fakeBridge();
  const { catalog, library, playlists } = appStores(bridge);
  const noop = () => {};
  render(Search, {
    catalog,
    library,
    playlists,
    account: 'connected',
    youtube: null,
    soundcloud: soundcloudStatus({ account: 'disconnected' }),
    spotifyPlayback: null,
    onspotifyconnect: noop,
    onsignin: noop,
    onresume: noop,
    onsoundcloudlogin: noop,
    onsoundcloudresume: noop,
    onsettings: noop,
    onplay: noop,
    onqueue: noop,
    onopen: noop,
  });
  return { catalog, bridge };
}

describe('Search', () => {
  it('shows a dismissed notice again for the next search', async () => {
    const { catalog, bridge } = open();
    // The page asks Rust for its search on opening; let that answer land first.
    await waitFor(() => expect(bridge.calls).toContain('getSearch'));
    await new Promise((resolve) => setTimeout(resolve, 20));
    catalog.search = searchView('night drive', 'soundcloud', { revision: 10 });
    await fireEvent.click(await screen.findByRole('button', { name: 'Dismiss SoundCloud notice' }));
    expect(screen.queryByText('Connect SoundCloud to search it')).toBeNull();

    catalog.search = searchView('another query', 'soundcloud', { revision: 11 });

    await waitFor(() => expect(screen.getByText('Connect SoundCloud to search it')).toBeTruthy());
  });

  it('dismisses the paused Spotify notice when its dismiss button is clicked', async () => {
    const bridge = fakeBridge();
    const { catalog, library, playlists } = appStores(bridge);
    const noop = () => {};
    render(Search, {
      catalog,
      library,
      playlists,
      account: 'connected',
      youtube: null,
      soundcloud: null,
      spotifyPlayback: spotifyPlayback({ connected: true, paused: { kind: 'login' } }),
      onspotifyconnect: noop,
      onsignin: noop,
      onresume: noop,
      onsoundcloudlogin: noop,
      onsoundcloudresume: noop,
      onsettings: noop,
      onplay: noop,
      onqueue: noop,
      onopen: noop,
    });
    await waitFor(() => expect(bridge.calls).toContain('getSearch'));
    catalog.search = searchView('night drive', 'spotify', { revision: 10 });

    const dismiss = await screen.findByRole('button', { name: 'Dismiss Spotify notice' });
    await fireEvent.click(dismiss);

    expect(screen.queryByText('Spotify search is paused')).toBeNull();
  });
});
