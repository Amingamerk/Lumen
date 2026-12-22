import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, tracks } from '../lib/testing';
import { deferred } from '../lib/testing/deferred';
import type { PullPlaylistResult, SpotifyImport } from '../lib/ipc';
import { formatClock } from '../lib/format';
import { spotifyImport } from '../lib/testing/fixtures';
import { LibraryStore } from '../lib/stores/library.svelte';
import { PlaylistsStore } from '../lib/stores/playlists.svelte';
import Playlist from './Playlist.svelte';

async function open(importedFrom?: 'spotify' | 'youtube' | 'soundcloud') {
  const bridge = fakeBridge();
  bridge.lists = [
    { id: 'mine', name: 'Mine', entries: tracks().slice(0, 2), importedFrom },
  ];
  const library = new LibraryStore(bridge);
  const playlists = new PlaylistsStore(bridge);
  await playlists.connect();
  const said: string[] = [];
  const view = render(Playlist, {
    spotify: null,
    playlists,
    library,
    id: 'mine',
    matched: 0,
    shuffle: false,
    onshuffle: () => {},
    onqueue: () => {},
    onsay: (message: string) => said.push(message),
    onremove: () => {},
  });
  const tell = (spotify: SpotifyImport) => view.rerender({ spotify });
  return { bridge, said, tell };
}

describe('Playlist', () => {
  it('offers to pull new songs only for an imported playlist', async () => {
    await open();
    expect(screen.queryByRole('button', { name: 'Pull new songs' })).toBeNull();
  });

  it('pulls new songs, shows it is busy meanwhile and says how many came', async () => {
    const { bridge, said } = await open('spotify');
    const answer = deferred<PullPlaylistResult>();
    bridge.pullPlaylistUpdates = vi.fn(() => answer.promise);

    await fireEvent.click(screen.getByRole('button', { name: 'Pull new songs' }));

    const busy = await screen.findByRole('button', { name: 'Pulling…' });
    expect((busy as HTMLButtonElement).disabled).toBe(true);
    answer.resolve({ added: 2, signingIn: false });
    await waitFor(() => expect(said).toEqual(['Added 2 new songs']));
    expect(bridge.pullPlaylistUpdates).toHaveBeenCalledWith('mine');
    expect(
      (screen.getByRole('button', { name: 'Pull new songs' }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it('says so when there was nothing new, and says one song in the singular', async () => {
    const { bridge, said } = await open('youtube');
    bridge.pullAdded = 0;
    await fireEvent.click(screen.getByRole('button', { name: 'Pull new songs' }));
    await waitFor(() => expect(said).toEqual(['Already up to date']));

    bridge.pullAdded = 1;
    await fireEvent.click(screen.getByRole('button', { name: 'Pull new songs' }));
    await waitFor(() => expect(said).toEqual(['Already up to date', 'Added 1 new song']));
  });

  it('asks for a Spotify sign-in when the pull has to wait for one', async () => {
    const { bridge, said } = await open('spotify');
    bridge.pullSigningIn = true;
    bridge.pullAdded = 0;

    await fireEvent.click(screen.getByRole('button', { name: 'Pull new songs' }));

    await waitFor(() => expect(said).toHaveLength(1));
    expect(said[0]).toMatch(/Sign in to Spotify/);
  });

  it('says nothing of its own when the pull fails: the failure is shown as one', async () => {
    const { bridge, said } = await open('soundcloud');
    bridge.failCommands = 'SoundCloud is cooling down';

    await fireEvent.click(screen.getByRole('button', { name: 'Pull new songs' }));

    await waitFor(() =>
      expect(
        (screen.getByRole('button', { name: 'Pull new songs' }) as HTMLButtonElement).disabled,
      ).toBe(false),
    );
    expect(said).toEqual([]);
  });

  const untilMs = new Date(2026, 9, 14, 15, 30).getTime();
  const waiting = () =>
    spotifyImport({ revision: 1, state: 'coolingDown', untilMs, update: true });
  const line = `Spotify: Asked to slow down, goes on after ${formatClock(untilMs)}`;
  const spoken = () => screen.getByRole('status').textContent?.trim();

  it.each([
    ['goes on', spotifyImport({ revision: 2, state: 'importing', update: true })],
    ['ends', spotifyImport({ revision: 2, state: 'done', update: true })],
    ['is cancelled', spotifyImport({ revision: 2, state: 'idle' })],
  ])('says why a Spotify pull waits, until it %s', async (_, after) => {
    const { tell } = await open('spotify');
    // The live region is there before its words, so they are read out.
    const region = screen.getByRole('status');
    expect(region.textContent?.trim()).toBe('');

    await tell(waiting());
    expect(spoken()).toBe(line);
    expect(screen.getByRole('status')).toBe(region);

    await tell(after);
    expect(spoken()).toBe('');
  });

  it('leaves the words alone when the same wait is told again, so they are read once', async () => {
    const { tell } = await open('spotify');
    await tell(waiting());
    const changes: MutationRecord[] = [];
    const watcher = new MutationObserver((records) => changes.push(...records));
    watcher.observe(screen.getByRole('status'), {
      subtree: true,
      childList: true,
      characterData: true,
    });

    await tell({ ...waiting(), revision: 2, read: 3 });
    changes.push(...watcher.takeRecords());
    watcher.disconnect();

    expect(changes).toEqual([]);
  });

  it('says nothing of a Spotify wait on a playlist from another service', async () => {
    const { tell } = await open('youtube');
    await tell(waiting());
    expect(screen.queryByText(line)).toBeNull();
  });
});
