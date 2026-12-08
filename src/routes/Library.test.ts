import { render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../lib/testing';
import LibraryPage from '../lib/testing/LibraryPage.svelte';
import { LibraryStore } from '../lib/stores/library.svelte';
import { PlaylistsStore } from '../lib/stores/playlists.svelte';
import { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';
import { SpotifyStore } from '../lib/stores/spotify.svelte';
import { YoutubeImportStore } from '../lib/stores/youtubeImport.svelte';
import type { LibraryArtist } from '../lib/ipc';

function artist(name: string, trackCount: number): LibraryArtist {
  return { name, trackCount, coverTrack: null, sources: ['youtube'] };
}

function open(artists: LibraryArtist[]) {
  const bridge = fakeBridge();
  // A new array on every ask, as Rust's answer is.
  bridge.getLibraryArtists = async () => {
    bridge.calls.push('getLibraryArtists');
    return artists.map((one) => ({ ...one }));
  };
  const library = new LibraryStore(bridge);
  const playlists = new PlaylistsStore(bridge);
  playlists.playlists = [];
  const spotify = new SpotifyStore(bridge);
  const soundcloudImport = new SoundcloudImportStore(bridge);
  const youtubeImport = new YoutubeImportStore(bridge);
  render(LibraryPage, { playlists, library, spotify, soundcloudImport, youtubeImport });
  const asks = () => bridge.calls.filter((call) => call === 'getLibraryArtists').length;
  return { bridge, library, asks };
}

describe('Library', () => {
  it('asks for the artists once, not again for every answer', async () => {
    const { asks, library } = open([artist('Boards of Canada', 3)]);

    await waitFor(() => expect(library.artists).not.toBeNull());
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(asks()).toBe(1);
  });

  it('lists the artists by name', async () => {
    open([artist('Zed', 9), artist('Abba', 1)]);

    const grid = await screen.findByRole('list', { name: 'Artists' });
    const text = grid.textContent ?? '';
    expect(text.indexOf('Abba')).toBeGreaterThanOrEqual(0);
    expect(text.indexOf('Abba')).toBeLessThan(text.indexOf('Zed'));
  });
});
