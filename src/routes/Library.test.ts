import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';
import {
  fakeBridge,
  matching,
  soundcloudImport,
  soundcloudStatus,
  spotifyImport,
  tracks,
  youtubeImport,
} from '../lib/testing';
import { deferred } from '../lib/testing/deferred';
import { readAppCss } from '../lib/testing/css';
import LibraryPage from '../lib/testing/LibraryPage.svelte';
import { LibraryStore } from '../lib/stores/library.svelte';
import { PlaylistsStore } from '../lib/stores/playlists.svelte';
import { SoundcloudImportStore } from '../lib/stores/soundcloudImport.svelte';
import { SpotifyStore } from '../lib/stores/spotify.svelte';
import { YoutubeImportStore } from '../lib/stores/youtubeImport.svelte';
import type { LibraryArtist, TrackRow } from '../lib/ipc';

const css = readAppCss();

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

type Kind = 'All' | 'Playlists' | 'Artists' | 'Liked songs';
type Source = null | 'youtube' | 'soundcloud' | 'spotify';

const NAMES = { youtube: 'YouTube Music', soundcloud: 'SoundCloud', spotify: 'Spotify' } as const;
const TILES = {
  youtube: 'YouTube Music likes',
  soundcloud: 'SoundCloud likes',
  spotify: 'Spotify liked songs',
} as const;
const SOURCES = ['youtube', 'soundcloud', 'spotify'] as const;

interface Full {
  lumenLikes?: number;
  imported?: number;
  updatable?: boolean;
  account?: 'connected' | 'disconnected';
}

/** The Library with a playlist, an artist and liked songs from every service. */
function openFull({ lumenLikes = 2, imported = 3, updatable = true, account = 'connected' }: Full = {}) {
  const bridge = fakeBridge();
  const library = new LibraryStore(bridge);
  library.summary = {
    revision: 1,
    likedCount: lumenLikes,
    playedCount: 0,
    problem: null,
  } as unknown as typeof library.summary;
  const artists = SOURCES.map((source) => ({
    name: `${NAMES[source]} artist`,
    trackCount: 1,
    coverTrack: null,
    sources: [source],
  }));
  bridge.getLibraryArtists = async () => artists;
  library.artists = artists;
  const playlists = new PlaylistsStore(bridge);
  playlists.playlists = SOURCES.map((source) => ({
    id: `${source}-1`,
    name: `${NAMES[source]} mix`,
    trackCount: 1,
    coverTrack: null,
    importedFrom: source,
  })) as unknown as typeof playlists.playlists;
  const spotify = new SpotifyStore(bridge);
  spotify.status = spotifyImport({ state: 'done', imported, updatable });
  spotify.matching = matching({ state: 'done', matched: 2, total: 3 });
  const soundcloudImports = new SoundcloudImportStore(bridge);
  soundcloudImports.status = soundcloudImport({ state: 'done', imported, updatable });
  const youtubeImports = new YoutubeImportStore(bridge);
  youtubeImports.status = youtubeImport({ state: 'done', imported, updatable });
  const onsettings = vi.fn();
  render(LibraryPage, {
    playlists,
    library,
    spotify,
    soundcloudImport: soundcloudImports,
    youtubeImport: youtubeImports,
    account,
    soundcloud: soundcloudStatus({ account }),
    onsettings,
  });
  return { bridge, library, onsettings };
}

async function choose(kind: Kind, source: Source) {
  await fireEvent.click(screen.getByRole('radio', { name: kind }));
  if (source) await fireEvent.click(chip(source));
}

const chip = (source: NonNullable<Source>) =>
  screen.getByRole('button', { name: new RegExp(`^${NAMES[source].replace(' ', '\\s+')}$`) });

const region = (name: string | RegExp) => screen.queryByRole('region', { name });

describe('the Library filters', () => {
  const kinds: Kind[] = ['All', 'Playlists', 'Artists', 'Liked songs'];
  const sources: Source[] = [null, ...SOURCES];
  const cases = kinds.flatMap((kind) => sources.map((source) => [kind, source] as const));

  it.each(cases)('%s with source %s', async (kind, source) => {
    openFull();
    await choose(kind, source);
    const text = (document.body.textContent ?? '').replace(/\s+/g, ' ');
    const shown = source ? [source] : [...SOURCES];
    const all = kind === 'All';

    // Playlists and artists, only under their chips and only from the source.
    expect(region('Playlists') !== null).toBe(all || kind === 'Playlists');
    expect(region('Artists') !== null).toBe(all || kind === 'Artists');
    for (const one of SOURCES) {
      const included = shown.includes(one);
      expect(text.includes(`${NAMES[one]} mix`)).toBe(included && (all || kind === 'Playlists'));
      expect(text.includes(`${NAMES[one]} artist`)).toBe(included && (all || kind === 'Artists'));
      expect(text.includes(TILES[one])).toBe(all ? included : kind === 'Liked songs' && !source);
    }

    // The songs themselves, only under "Liked songs".
    for (const one of SOURCES) {
      expect(region(new RegExp(`^Imported from ${NAMES[one]}`)) !== null).toBe(
        kind === 'Liked songs' && source === one,
      );
    }
    expect(region(/^Liked songs\s+2 songs$/) !== null).toBe(kind === 'Liked songs' && !source);
    expect(text).not.toContain('No liked songs yet');

    // One service header with a source, none without.
    expect(screen.queryAllByRole('button', { name: 'Update' })).toHaveLength(source ? 1 : 0);
    expect(text).not.toMatch(/\d+ of \d+ matched/);
  });

  it('shows the imported tiles when only the services have liked songs', async () => {
    openFull({ lumenLikes: 0 });
    await choose('Liked songs', null);

    expect(screen.getByRole('region', { name: 'Imported liked songs' })).toBeTruthy();
    expect(screen.queryByText('No liked songs yet')).toBeNull();
  });

  it('says there are no liked songs when there are none anywhere', async () => {
    openFull({ lumenLikes: 0, imported: 0 });
    await choose('Liked songs', null);

    expect(screen.getByText('No liked songs yet')).toBeTruthy();
  });

  it.each(SOURCES)('opens the %s liked songs from their tile', async (source) => {
    openFull();

    await fireEvent.click(await screen.findByRole('button', { name: `${TILES[source]}, 3 songs` }));

    expect(screen.getByRole<HTMLInputElement>('radio', { name: 'Liked songs' }).checked).toBe(true);
    expect(chip(source).getAttribute('aria-pressed')).toBe('true');
    expect(region(new RegExp(`^Imported from ${NAMES[source]}`))).toBeTruthy();
  });

  it("opens Lumen's own liked songs from their tile, with no source", async () => {
    openFull();

    await fireEvent.click(await screen.findByRole('button', { name: 'Liked songs, 2 songs' }));

    expect(region(/^Liked songs\s+2 songs$/)).toBeTruthy();
    for (const source of SOURCES) {
      expect(chip(source).getAttribute('aria-pressed')).not.toBe('true');
    }
  });

  it('does not count Lumen\'s own liked songs as YouTube Music\'s', async () => {
    openFull({ imported: 0 });
    await choose('All', 'youtube');

    expect(region('Liked songs')).toBeNull();
  });

  it.each(SOURCES)('lands on the %s liked songs from the sidebar', async (source) => {
    const { library } = openFull();

    library.go(source);

    await waitFor(() => expect(region(new RegExp(`^Imported from ${NAMES[source]}`))).toBeTruthy());
    expect(screen.getByRole<HTMLInputElement>('radio', { name: 'Liked songs' }).checked).toBe(true);
  });

  it.each([
    ['Playlists', 'No playlists from SoundCloud yet'],
    ['Artists', 'No artists from SoundCloud yet'],
  ] as const)('says so when %s holds nothing from the source', async (kind, words) => {
    const bridge = fakeBridge();
    const library = new LibraryStore(bridge);
    bridge.getLibraryArtists = async () => [];
    library.artists = [];
    const playlists = new PlaylistsStore(bridge);
    playlists.playlists = [];
    render(LibraryPage, {
      playlists,
      library,
      spotify: new SpotifyStore(bridge),
      soundcloudImport: new SoundcloudImportStore(bridge),
      youtubeImport: new YoutubeImportStore(bridge),
    });
    await choose(kind, 'soundcloud');

    expect(await screen.findByText(words)).toBeTruthy();
  });

  it.each(['youtube', 'soundcloud'] as const)(
    'offers Settings for a disconnected %s that has imported songs',
    async (source) => {
      const { onsettings } = openFull({ account: 'disconnected' });
      await choose('Playlists', source);

      expect(screen.getByText(new RegExp(`${NAMES[source]} is not connected`))).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'Update' })).toBeNull();
      await fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));
      expect(onsettings).toHaveBeenCalledOnce();
    },
  );

  it('leaves disconnected services out of Update all', async () => {
    const { bridge } = openFull({ account: 'disconnected' });

    await fireEvent.click(screen.getByRole('button', { name: 'Update all' }));

    expect(bridge.commands).toEqual([['updateFromSpotify']]);
  });

  it.each([
    ['youtube', ['Import again']],
    ['soundcloud', ['Import again']],
    ['spotify', ['Import again', 'Review doubtful matches']],
  ] as const)('gives %s the same actions, with %j in the menu', async (source, items) => {
    openFull();
    await choose('All', source);

    expect(screen.getByRole('button', { name: 'Update' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Review matches' })).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'More import actions' }));
    expect(screen.getAllByRole('menuitem').map((item) => item.textContent?.trim())).toEqual([...items]);
  });
});

describe('the liked cover', () => {
  const rule = (selector: string) => {
    const start = css.indexOf(`\n  ${selector} {`);
    expect(start).toBeGreaterThanOrEqual(0);
    return css.slice(start, css.indexOf('}', start));
  };

  it('is a square on a card, with a heart in proportion', () => {
    const cover = rule('.card-cover .liked-cover');
    expect(cover).toContain('aspect-ratio: 1');
    expect(cover).toContain('container-type: inline-size');
    expect(cover).not.toContain('backdrop-filter');
    expect(cover).not.toContain('animation');
    expect(rule('.card-cover .liked-cover > svg')).toContain('clamp(44px, 34cqi, 64px)');
  });

  it('is drawn in the cards and keeps the small heart in the list rows', async () => {
    openFull();
    const tile = await screen.findByRole('button', { name: 'SoundCloud likes, 3 songs' });
    expect(tile.parentElement?.querySelector('.card-cover .liked-cover[data-source="soundcloud"]')).toBeTruthy();

    await fireEvent.click(screen.getByRole('button', { name: 'Show the library as a list' }));

    const heart = document.querySelector('.library-cover .liked-cover svg');
    expect(heart?.getAttribute('width')).toBe('18');
  });

  it('opens the Stats tab from Library and shows listening stats', async () => {
    const { bridge } = openFull();
    bridge.listeningStatsByRange = {
      week: {
        range: 'week',
        totalPlays: 7,
        totalListenedMs: 1_200_000,
        uniqueTracks: 4,
        services: [
          { source: 'youtube', plays: 5, listenedMs: 900_000 },
          { source: 'soundcloud', plays: 2, listenedMs: 300_000 },
          { source: 'spotify', plays: 0, listenedMs: 0 },
        ],
        topTracks: [],
        topArtists: [],
      },
    };

    await fireEvent.click(screen.getByRole('radio', { name: 'Stats' }));

    expect(await screen.findByText('Across services')).toBeTruthy();
    expect(screen.getByText('7')).toBeTruthy();
  });
});

describe('the Library header', () => {
  it('keeps the view tabs apart from the source filters', () => {
    openFull();

    const tabs = screen.getByRole('group', { name: 'Show your library' });
    expect(tabs.classList.contains('library-tabs')).toBe(true);
    expect(within(tabs).getAllByRole('radio').map((r) => r.getAttribute('value'))).toEqual([
      'all',
      'playlists',
      'artists',
      'liked',
      'stats',
    ]);
    const filters = screen.getByRole('group', { name: 'Filter by source' });
    expect(tabs.contains(filters)).toBe(false);
    expect(within(filters).getAllByRole('button').map((b) => b.textContent?.replace(/\s+/g, ' ').trim())).toEqual([
      'YouTube Music',
      'SoundCloud',
      'Spotify',
    ]);
  });

  it('puts Update all in the heading row, and the update progress below it', () => {
    openFull();

    const head = screen.getByRole('heading', { level: 1, name: 'Library' }).parentElement as HTMLElement;
    expect(head.classList.contains('library-head')).toBe(true);
    expect(within(head).getByRole('button', { name: 'Update all' })).toBeTruthy();
  });
});

describe('Liked songs filter', () => {
  const song = (n: number, title: string): TrackRow => ({
    ...tracks()[0],
    id: `f${n}`,
    title,
    artists: ['Mira Sol'],
    album: null,
    unmatched: false,
  });

  /** Ten liked songs, "Paper Harbor" at places 2 and 7. */
  async function openLiked(count = 10) {
    const bridge = fakeBridge();
    const rows = Array.from({ length: count }, (_, at) =>
      song(at, at === 2 || at === 7 ? 'Paper Harbor' : `Song ${at}`),
    );
    bridge.rowsById = new Map(rows.map((row) => [row.id, row]));
    bridge.likedIds = rows.map((row) => row.id);
    const library = new LibraryStore(bridge);
    await library.connect();
    const playlists = new PlaylistsStore(bridge);
    playlists.playlists = [];
    render(LibraryPage, {
      playlists,
      library,
      spotify: new SpotifyStore(bridge),
      soundcloudImport: new SoundcloudImportStore(bridge),
      youtubeImport: new YoutubeImportStore(bridge),
    });
    await fireEvent.click(chip('Liked songs'));
    await screen.findByRole('button', { name: 'Play Song 0 by Mira Sol' });
    return { bridge, library };
  }

  const chip = (name: string) => screen.getByRole('radio', { name });
  const box = () => screen.getByRole('searchbox', { name: 'Search in liked songs' });
  const type = (text: string) => fireEvent.input(box(), { target: { value: text } });
  const numbers = () =>
    [...document.querySelectorAll('[data-track-row] .track-number')].map((cell) =>
      cell.textContent?.trim(),
    );
  const shown = (places: string[]) => waitFor(() => expect(numbers()).toEqual(places));
  const whole = () => waitFor(() => expect(numbers().slice(0, 3)).toEqual(['1', '2', '3']));

  it('has no box for a few liked songs', async () => {
    await openLiked(7);
    expect(screen.queryByRole('searchbox')).toBeNull();
  });

  it('shows the matching songs under their own places and plays the one pressed', async () => {
    const { bridge } = await openLiked();

    await type('harbor');
    await shown(['3', '8']);
    const plays = screen.getAllByRole('button', { name: 'Play Paper Harbor by Mira Sol' });
    await fireEvent.click(plays[1]);

    await waitFor(() =>
      expect(bridge.commands).toContainEqual(['playList', { kind: 'liked' }, 7, 'f7']),
    );
  });

  it('shows the hearts of found songs that were never on screen as liked', async () => {
    const { library } = await openLiked(120);

    await type('song 119');
    await shown(['120']);

    expect(library.isLiked('f119')).toBe(true);
  });

  it('shows the whole list again when Escape clears the box', async () => {
    await openLiked();
    await type('harbor');
    await shown(['3', '8']);

    await fireEvent.keyDown(box(), { key: 'Escape' });

    expect((box() as HTMLInputElement).value).toBe('');
    await whole();
  });

  it('says so when nothing is found', async () => {
    await openLiked();

    await type('zebra');

    await screen.findByRole('heading', { name: 'Nothing matches' });
    expect(screen.getByText(/Press Escape in the search box to see every song\./)).toBeTruthy();
    expect(numbers()).toEqual([]);
  });

  it('follows likes and unlikes while the search is open', async () => {
    const { bridge } = await openLiked();
    await type('harbor');
    await shown(['3', '8']);

    await bridge.unlikeTrack('f0');
    await shown(['2', '7']);
    await bridge.unlikeTrack('f2');
    await shown(['6']);
    await bridge.likeTrack('f2');
    await shown(['1', '7']);
  });

  it('keeps a song unliked when an answer from before the unlike comes late', async () => {
    const { bridge, library } = await openLiked();
    const first = deferred<undefined>();
    bridge.beforeFind = () => first.promise;
    await type('harbor');

    await bridge.unlikeTrack('f2');
    bridge.beforeFind = null;
    first.resolve(undefined);
    await shown(['7']);

    expect(library.isLiked('f2')).toBe(false);
  });

  it('starts with an empty box after a visit to another tab', async () => {
    await openLiked();
    await type('harbor');
    await shown(['3', '8']);

    await fireEvent.click(chip('All'));
    await fireEvent.click(chip('Liked songs'));

    expect((box() as HTMLInputElement).value).toBe('');
    await whole();
  });
});
