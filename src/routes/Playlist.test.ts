import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, tracks } from '../lib/testing';
import { deferred } from '../lib/testing/deferred';
import type { PullPlaylistResult, SpotifyImport, TrackRow } from '../lib/ipc';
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

describe('Playlist filter', () => {
  const song = (n: number, title: string, album: string | null = null): TrackRow => ({
    ...tracks()[0],
    id: `f${n}`,
    title,
    artists: ['Mira Sol'],
    album,
    unmatched: false,
  });
  /** Ten songs; "Harbor" is at places 2 and 7, and place 7 is place 2's song again. */
  const entries = () => {
    const rows = Array.from({ length: 10 }, (_, at) => song(at, `Song ${at}`));
    rows[2] = song(2, 'Paper Harbor');
    rows[7] = rows[2];
    return rows;
  };

  async function openLong(rows = entries()) {
    const bridge = fakeBridge();
    bridge.lists = [
      { id: 'long', name: 'Long', entries: rows },
      { id: 'other', name: 'Other', entries: entries() },
    ];
    const library = new LibraryStore(bridge);
    const playlists = new PlaylistsStore(bridge);
    await playlists.connect();
    const onremove = vi.fn();
    const view = render(Playlist, {
      spotify: null,
      playlists,
      library,
      id: 'long',
      matched: 0,
      shuffle: false,
      onshuffle: () => {},
      onqueue: () => {},
      onsay: () => {},
      onremove,
    });
    await screen.findByRole('button', { name: 'Play Song 0 by Mira Sol' });
    return { bridge, playlists, onremove, view };
  }

  const box = () => screen.getByRole('searchbox', { name: 'Search in this playlist' });
  const type = (text: string) => fireEvent.input(box(), { target: { value: text } });
  const numbers = () =>
    [...document.querySelectorAll('[data-track-row] .track-number')].map((cell) =>
      cell.textContent?.trim(),
    );
  const shown = (places: string[]) => waitFor(() => expect(numbers()).toEqual(places));

  it('has no box for a playlist of a few songs', async () => {
    await open();
    expect(screen.queryByRole('searchbox')).toBeNull();
  });

  it('shows the matching songs under their own places and plays the one pressed', async () => {
    const { bridge } = await openLong();

    await type('harbor');
    await shown(['3', '8']);
    const plays = screen.getAllByRole('button', { name: 'Play Paper Harbor by Mira Sol' });
    await fireEvent.click(plays[1]);

    await waitFor(() =>
      expect(bridge.commands).toContainEqual(['playList', { kind: 'playlist', id: 'long' }, 7, 'f2']),
    );
  });

  it('removes the entry shown, and offers no moving', async () => {
    const { onremove } = await openLong();
    await type('harbor');
    await shown(['3', '8']);

    const removes = screen.getAllByRole('button', { name: 'Remove Paper Harbor from this playlist' });
    await fireEvent.click(removes[1]);
    expect(onremove).toHaveBeenCalledWith('long', 7, expect.objectContaining({ id: 'f2' }));

    await fireEvent.contextMenu(document.querySelectorAll('[data-track-row]')[1]);
    expect(screen.getByRole('menuitem', { name: 'Remove from playlist' })).toBeTruthy();
    expect(screen.queryByRole('menuitem', { name: /Move (up|down)/ })).toBeNull();
  });

  it('shows the whole list again when Escape clears the box', async () => {
    await openLong();
    await type('harbor');
    await shown(['3', '8']);

    await fireEvent.keyDown(box(), { key: 'Escape' });

    expect((box() as HTMLInputElement).value).toBe('');
    await waitFor(() => expect(numbers().slice(0, 3)).toEqual(['1', '2', '3']));
  });

  it('says so when nothing is found, and keeps the whole numbers in the hero', async () => {
    await openLong();

    await type('zebra');

    await screen.findByRole('heading', { name: 'Nothing matches' });
    expect(screen.getByText(/Press Escape in the search box to see every song\./)).toBeTruthy();
    expect(screen.getByText('10 songs')).toBeTruthy();
    expect(numbers()).toEqual([]);
  });

  it('starts with an empty box on another playlist', async () => {
    const { view } = await openLong();
    await type('harbor');
    await shown(['3', '8']);

    await view.rerender({ id: 'other' });
    await waitFor(() => expect((box() as HTMLInputElement).value).toBe(''));
    await view.rerender({ id: 'long' });

    await waitFor(() => expect(numbers().slice(0, 3)).toEqual(['1', '2', '3']));
    expect((box() as HTMLInputElement).value).toBe('');
  });

  it('asks one question at a time and drops an answer that is out of date', async () => {
    const { bridge } = await openLong();
    const first = deferred<undefined>();
    bridge.beforeFind = (text) => (text === 's' ? first.promise : undefined);

    await type('s');
    await type('so');
    await type('harbor');
    expect(bridge.finds.map((asked) => asked.text)).toEqual(['s']);

    first.resolve(undefined);
    await shown(['3', '8']);
    expect(bridge.finds.map((asked) => asked.text)).toEqual(['s', 'harbor']);
  });

  it('drops an answer that comes after the box was cleared', async () => {
    const { bridge } = await openLong();
    const first = deferred<undefined>();
    bridge.beforeFind = () => first.promise;
    await type('harbor');

    await type('');
    first.resolve(undefined);
    await first.promise;
    await new Promise((done) => setTimeout(done));

    expect(numbers().slice(0, 3)).toEqual(['1', '2', '3']);
  });

  it('drops the old matches when a search fails, until one works again', async () => {
    const { bridge } = await openLong();
    const whole = () => waitFor(() => expect(numbers().slice(0, 3)).toEqual(['1', '2', '3']));
    const fail = () => (bridge.beforeFind = () => Promise.reject('the library failed'));
    await type('harbor');
    await shown(['3', '8']);

    fail();
    await type('paper');
    await whole();
    expect(screen.queryByText('2 matches')).toBeNull();

    bridge.beforeFind = null;
    await type('harbor');
    await shown(['3', '8']);

    fail();
    await type('paper');
    await whole();
    await type('');
    await whole();
    expect(screen.queryByText('2 matches')).toBeNull();
  });

  it('keeps the box it has the keyboard in when the list gets short', async () => {
    const { bridge } = await openLong(entries().slice(0, 8));
    (box() as HTMLInputElement).focus();
    await type('harbor');
    await bridge.removeFromPlaylist('long', 0, 'f0');
    await screen.findByText('7 songs');

    await fireEvent.keyDown(box(), { key: 'Escape' });
    await waitFor(() => expect(numbers()).toHaveLength(7));
    expect(document.activeElement).toBe(box());

    await fireEvent.blur(box());
    await waitFor(() => expect(screen.queryByRole('searchbox')).toBeNull());
  });

  it('follows the playlist while the filter is on', async () => {
    const { bridge } = await openLong();
    await type('harbor');
    await shown(['3', '8']);

    await bridge.removeFromPlaylist('long', 0, 'f0');
    await shown(['2', '7']);

    await bridge.undoPlaylistRemoval(1);
    await shown(['3', '8']);
  });

  it('reads out how many matched once the typing has stopped', async () => {
    await openLong();
    vi.useFakeTimers();
    try {
      const said = () => screen.getByTestId('found-spoken').textContent?.trim();
      await type('harbo');
      await vi.advanceTimersByTimeAsync(300);
      expect(said()).toBe('');
      await type('harbor');
      await vi.advanceTimersByTimeAsync(300);
      expect(said()).toBe('');

      await vi.advanceTimersByTimeAsync(1000);

      expect(said()).toBe('2 matches');
      expect(screen.getByTestId('found-spoken').getAttribute('role')).toBe('status');
    } finally {
      vi.useRealTimers();
    }
  });
});
