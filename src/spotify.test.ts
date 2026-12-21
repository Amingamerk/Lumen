// The Spotify import, driven through the whole app against the fake Rust side.
import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it } from 'vitest';
import App from './App.svelte';
import type { SpotifyImport, TrackRow } from './lib/ipc';
import {
  appStores,
  fakeBridge,
  matching,
  spotifyImport,
  spotifyPlayback,
  tracks,
} from './lib/testing';

const sidebar = () => within(screen.getByRole('navigation', { name: 'Main' }));
const main = () => within(screen.getByRole('main'));
const button = (name: string) => main().getByRole('button', { name });
const noButton = (name: string | RegExp) => main().queryByRole('button', { name });

const unmatched = (title: string, id: string): TrackRow => ({
  ...tracks()[0],
  id,
  title,
  unmatched: true,
  sources: [{ source: 'spotify', badge: 'SP' }],
});

async function openImport(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
  await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
  await fireEvent.click(await main().findByRole('button', { name: 'Spotify' }));
  // The imported songs are listed under the Liked songs chip.
  await fireEvent.click(main().getByRole('radio', { name: 'Liked songs' }));
  return bridge;
}

/** Settings, where matching is followed. */
async function openSettings(bridge = fakeBridge()) {
  render(App, { props: appStores(bridge) });
  await waitFor(() => expect(bridge.calls).toContain('getSpotifyImport'));
  await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  return bridge;
}

function withState(change: Partial<SpotifyImport> & Pick<SpotifyImport, 'state'>) {
  const bridge = fakeBridge();
  bridge.spotify = spotifyImport(change);
  return bridge;
}

describe('the Spotify import', () => {
  it('offers the import and asks Rust for it', async () => {
    const bridge = await openImport();

    await fireEvent.click(button('Import from Spotify'));
    await fireEvent.click(screen.getByRole('button', { name: 'Continue to Spotify' }));

    expect(bridge.commands).toEqual([['importFromSpotify']]);
    expect(main().getByText('Nothing imported yet')).toBeTruthy();
  });

  it('shows the progress and the songs as they arrive', async () => {
    const bridge = await openImport();

    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    bridge.emitSpotify(spotifyImport({ revision: 1, state: 'importing', imported: 1, read: 1, total: 2 }));

    expect(await main().findByText('Importing: 1 of 2 songs')).toBeTruthy();
    expect(await main().findByText('Harbor Lights')).toBeTruthy();
    expect(noButton('Import from Spotify')).toBeNull();

    bridge.spotifySongs = [...bridge.spotifySongs, unmatched('Lamplighter', 's2')];
    bridge.emitSpotify(spotifyImport({ revision: 2, state: 'done', imported: 2, total: 2 }));

    expect(await main().findByText('Lamplighter')).toBeTruthy();
    expect(main().getByText('Import finished')).toBeTruthy();
    expect(button('Import from Spotify')).toBeTruthy();
  });

  it('says how far the playlists have come', async () => {
    const bridge = await openImport(
      withState({ revision: 1, state: 'importing', imported: 2, read: 2, total: 2 }),
    );
    expect(await main().findByText('Reading your playlists…')).toBeTruthy();

    bridge.emitSpotify(
      spotifyImport({
        revision: 2,
        state: 'importing',
        read: 2,
        total: 2,
        playlists: { done: 1, total: 3 },
      }),
    );

    expect(await main().findByText('Importing playlists: 1 of 3')).toBeTruthy();
  });

  it('marks an imported playlist in the sidebar and the library', async () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'spotify';
    render(App, { props: appStores(bridge) });

    const link = await sidebar().findByRole('link', { name: 'Night shift, playlist from Spotify' });
    expect(link.textContent).toContain('Playlist · Spotify');
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));

    const card = await main().findByRole('link', { name: /^Night shift, playlist from Spotify,/ });
    expect(within(card.parentElement as HTMLElement).getByTitle('Spotify')).toBeTruthy();
  });

  it('lists imported songs as not matched yet, with nothing that plays them', async () => {
    const bridge = withState({ state: 'idle', imported: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);

    const title = await main().findByText('Harbor Lights');
    const row = within(title.closest('[role="row"]') as HTMLElement);

    expect(row.getByText('Not matched yet')).toBeTruthy();
    expect(row.queryByRole('button', { name: /^Play |queue|next/i })).toBeNull();
    expect(row.getByRole('button', { name: 'Add Harbor Lights to a playlist' })).toBeTruthy();
    expect(title.closest('[data-unmatched]')).toBeTruthy();
  });

  it('lets a waiting song play and queue only while the playback account is connected', async () => {
    const bridge = fakeBridge();
    bridge.likedIds = ['s1'];
    bridge.rowsById.set('s1', unmatched('Harbor Lights', 's1'));
    render(App, { props: appStores(bridge) });
    await fireEvent.click(sidebar().getByRole('link', { name: 'Library' }));
    await fireEvent.click(await screen.findByRole('radio', { name: 'Liked songs' }));

    const title = await main().findByText('Harbor Lights');
    const row = within(title.closest('[role="row"]') as HTMLElement);
    const play = () => row.queryByRole('button', { name: /^Play Harbor Lights by/ });
    const next = () => row.queryByRole('button', { name: /Harbor Lights.* next/i });
    expect(play()).toBeNull();
    expect(next()).toBeNull();
    expect(title.closest('[data-unmatched]')).toBeTruthy();

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 2, connected: true }));

    await waitFor(() => expect(play()).toBeTruthy());
    expect(next()).toBeTruthy();
    expect(row.getByRole('button', { name: 'Start radio from Harbor Lights' })).toBeTruthy();
    expect(title.closest('[data-unmatched]')).toBeNull();
    expect(row.queryByText('Not matched yet')).toBeNull();
    await fireEvent.click(play() as HTMLElement);
    expect(bridge.commands).toEqual([['playList', { kind: 'liked' }, 0, 's1']]);

    bridge.emitSpotifyPlayback(spotifyPlayback({ revision: 3 }));

    await waitFor(() => expect(play()).toBeNull());
    expect(title.closest('[data-unmatched]')).toBeTruthy();
  });

  it.each([
    [{ state: 'coolingDown', untilMs: 0 } as const, /slow down/, null],
    [{ state: 'paused' } as const, /paused/, 'Resume import'],
    [
      { state: 'stopped', message: 'Lumen could not reach Spotify' } as const,
      /could not reach Spotify/,
      'Try again',
    ],
    [{ state: 'expired' } as const, /sign-in expired/, 'Log in again'],
  ])('says why it waits, and can be cancelled: %o', async (state, words, action) => {
    const bridge = await openImport(withState(state));

    expect(await main().findByText(words)).toBeTruthy();
    if (action) await fireEvent.click(button(action));
    await fireEvent.click(button('Cancel import'));

    expect(bridge.commands).toEqual([
      ...(action ? [['importFromSpotify']] : []),
      ['cancelSpotifyImport'],
    ]);
  });

  it.each([
    [{ state: 'idle' } as const, 'Import from Spotify'],
    [{ state: 'done' } as const, 'Import from Spotify'],
    [{ state: 'expired' } as const, 'Log in again'],
    [{ state: 'stopped', message: 'the sign-in took too long' } as const, 'Try again'],
  ])(
    'offers to forget a sign-in kept for matching: %o',
    async (state, action) => {
      const bridge = await openImport(
        withState({ ...state, imported: 1, revision: 1, signInKept: true }),
      );

      await fireEvent.click(await main().findByRole('button', { name: 'More import actions' }));
      await fireEvent.click(await screen.findByRole('menuitem', { name: 'Forget Spotify sign-in' }));

      expect(bridge.commands).toEqual([['cancelSpotifyImport']]);
      // No import is left to cancel, and the other button stays.
      expect(noButton('Cancel import')).toBeNull();
      expect(button(action)).toBeTruthy();

      bridge.emitSpotify(spotifyImport({ revision: 2, state: 'idle', imported: 1 }));
      await fireEvent.click(button('More import actions'));
      await waitFor(() =>
        expect(screen.queryByRole('menuitem', { name: 'Forget Spotify sign-in' })).toBeNull(),
      );
    },
  );

  it('offers nothing to forget when no sign-in is kept', async () => {
    await openImport(withState({ state: 'done', imported: 1 }));
    await main().findByText('Import finished');

    expect(noButton('Forget Spotify sign-in')).toBeNull();
  });

  it('keeps the list at its length while the next songs load', async () => {
    const bridge = withState({ revision: 1, state: 'importing', imported: 1, read: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    await main().findByText('Harbor Lights');

    // The next slice never arrives.
    bridge.getSpotifySlice = () => new Promise(() => {});
    bridge.emitSpotify(spotifyImport({ revision: 2, state: 'importing', imported: 120, read: 120 }));

    const table = main().getByRole('table');
    await waitFor(() => expect(table.getAttribute('aria-rowcount')).toBe('121'));
  });

  it('asks for the songs again only when more have been read', async () => {
    const bridge = withState({ revision: 1, state: 'importing', imported: 1, read: 1 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    await main().findByText('Harbor Lights');
    const asked = () => bridge.calls.filter((call) => call === 'getSpotifySlice').length;
    const before = asked();

    bridge.emitSpotify(
      spotifyImport({ revision: 2, state: 'coolingDown', untilMs: 0, imported: 1, read: 1 }),
    );
    await main().findByText(/slow down/);

    expect(asked()).toBe(before);
    bridge.emitSpotify(spotifyImport({ revision: 3, state: 'importing', imported: 1, read: 2 }));
    await waitFor(() => expect(asked()).toBe(before + 1));
  });

  it('ignores an event older than what it has heard', async () => {
    const bridge = await openImport(withState({ revision: 5, state: 'paused' }));
    await main().findByText(/paused/);

    bridge.emitSpotify(spotifyImport({ revision: 4, state: 'done' }));
    bridge.emitSpotify(spotifyImport({ revision: 6, state: 'expired' }));

    expect(await main().findByText(/sign-in expired/)).toBeTruthy();
    expect(main().queryByText('Import finished')).toBeNull();
  });

  it('plays a song once it is matched, without saying how far matching is', async () => {
    const bridge = withState({ state: 'done', imported: 2000 });
    bridge.spotifySongs = [unmatched('Harbor Lights', 's1')];
    await openImport(bridge);
    const title = await main().findByText('Harbor Lights');

    bridge.spotifySongs = [{ ...unmatched('Harbor Lights', 's1'), unmatched: undefined }];
    bridge.emitMatching(matching({ revision: 1, state: 'matching', matched: 312, total: 2000 }));

    const play = await main().findByRole('button', { name: /^Play Harbor Lights/ });
    expect(main().queryByText(/matched/)).toBeNull();
    expect(title.closest('[data-unmatched]')).toBeNull();
    await fireEvent.click(play);
    expect(bridge.commands).toEqual([['playList', { kind: 'spotify' }, 0, 's1']]);
  });

  it.each([
    [{ state: 'coolingDown', untilMs: 0 } as const, /Matching goes on after/, false],
    [
      { state: 'waiting', message: 'Log in to YouTube Music to match your songs' } as const,
      /Log in to YouTube Music/,
      true,
    ],
  ])('says why matching waits: %o', async (state, words, resumable) => {
    const bridge = withState({ state: 'done', imported: 1 });
    bridge.matching = matching({ ...state, total: 1 });
    await openSettings(bridge);

    expect(await main().findByText(words)).toBeTruthy();
    if (!resumable) return expect(noButton('Resume matching')).toBeNull();
    await fireEvent.click(button('Resume matching'));

    expect(bridge.commands).toEqual([['resumeMatching']]);
  });

  it('ignores a matching event older than what it has heard', async () => {
    const bridge = withState({ state: 'done', imported: 3 });
    bridge.matching = matching({ revision: 5, state: 'done', matched: 2, total: 3 });
    await openSettings(bridge);
    await main().findByText('2 of 3 matched');

    bridge.emitMatching(matching({ revision: 4, state: 'matching', matched: 1, total: 3 }));
    bridge.emitMatching(matching({ revision: 6, state: 'done', matched: 3, total: 3 }));

    expect(await main().findByText('3 of 3 matched')).toBeTruthy();
  });

  it('says in the tab when the import is not available', async () => {
    const bridge = fakeBridge();
    bridge.failSpotify = 'there is no library to import into';
    await openImport(bridge);

    expect(await main().findByText(/there is no library to import into/)).toBeTruthy();
  });
});

describe('an imported playlist', () => {
  const imported = () => {
    const bridge = fakeBridge();
    bridge.lists[0].importedFrom = 'spotify';
    return bridge;
  };

  async function openIt(bridge = imported()) {
    render(App, { props: appStores(bridge) });
    await fireEvent.click(
      await sidebar().findByRole('link', { name: 'Night shift, playlist from Spotify' }),
    );
    await main().findByRole('heading', { level: 1, name: 'Night shift' });
    return bridge;
  }

  it('shows a song as playable once it is matched', async () => {
    const bridge = imported();
    const [first, ...rest] = bridge.lists[0].entries;
    bridge.lists[0].entries = [{ ...first, unmatched: true }, ...rest];
    await openIt(bridge);
    expect(await main().findByText('Not matched yet')).toBeTruthy();

    bridge.lists[0].entries = [{ ...first, unmatched: undefined }, ...rest];
    bridge.emitMatching(matching({ revision: 1, state: 'matching', matched: 1, total: 2 }));

    await waitFor(() => expect(main().queryByText('Not matched yet')).toBeNull());
    expect(
      main().getByRole('button', { name: new RegExp(`^Play ${first.title}`) }),
    ).toBeTruthy();
  });

  it('can be renamed, have songs removed, and be deleted after asking', async () => {
    const bridge = await openIt();
    await main().findAllByRole('button', { name: /to a playlist$/ });

    await fireEvent.click(button('Remove Track 1 from this playlist'));
    await fireEvent.click(button('More options for Night shift'));
    expect(main().getByRole('menuitem', { name: /rename/i })).toBeTruthy();
    await fireEvent.click(main().getByRole('menuitem', { name: 'Delete playlist' }));
    await fireEvent.click(button('Delete the playlist Night shift'));
    expect(bridge.commands).toEqual([
      ['removeFromPlaylist', 'night-shift', 0, 'n1'],
      ['deletePlaylist', 'night-shift'],
    ]);
  });

  it('says why it is empty', async () => {
    const bridge = imported();
    bridge.lists[0].entries = [];
    await openIt(bridge);

    // It is the user's to fill here, like any playlist.
    expect(main().getByText(/no songs Lumen can import/)).toBeTruthy();
    expect(main().getByText(/Press the plus/)).toBeTruthy();
  });

  it('is offered when a song is added to a playlist', async () => {
    const bridge = imported();
    bridge.lists.push({ id: 'mine', name: 'Mine', entries: [] });
    await openIt(bridge);

    const [add] = await main().findAllByRole('button', { name: /to a playlist$/ });
    await fireEvent.click(add);

    const picker = within(await screen.findByRole('dialog'));
    expect(picker.getByRole('button', { name: /^Mine/ })).toBeTruthy();
    expect(picker.getByRole('button', { name: /^Night shift/ })).toBeTruthy();
  });

  it('does not slow the sidebar down when there are many', async () => {
    const bridge = fakeBridge();
    bridge.lists = Array.from({ length: 60 }, (_, n) => ({
      id: `p${n}`,
      name: `List ${n}`,
      entries: [],
    }));
    render(App, { props: appStores(bridge) });

    expect(await sidebar().findByRole('link', { name: 'List 0, playlist' })).toBeTruthy();
    const playlistList = sidebar().getByRole('list', { name: 'Playlists' });
    expect(playlistList.children.length).toBeLessThan(30);
    expect(within(playlistList).queryByRole('link', { name: 'List 59, playlist' })).toBeNull();
  });
});
