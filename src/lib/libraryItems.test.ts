import { describe, expect, it } from 'vitest';
import type { LibraryArtist, PlaylistSummary } from './ipc';
import { SOURCE_NAMES } from './sources';
import {
  SORT_NAMES,
  artistItems,
  itemLabel,
  itemLine,
  likedItems,
  playlistItems,
  sortItems,
} from './libraryItems';

function makePlaylist(overrides: Partial<PlaylistSummary> = {}): PlaylistSummary {
  return {
    id: 'pl-1',
    name: 'Road Trip',
    trackCount: 12,
    durationMs: 2_400_000,
    withoutLength: 0,
    coverTrack: 'track-1',
    importedFrom: null,
    ...overrides,
  };
}

function makeArtist(overrides: Partial<LibraryArtist> = {}): LibraryArtist {
  return {
    name: 'Metric',
    trackCount: 5,
    coverTrack: 'track-9',
    sources: ['youtube'],
    ...overrides,
  };
}

describe('likedItems', () => {
  it('returns only liked lists with positive counts in fixed order', () => {
    const items = likedItems({ lumen: 3, spotify: 0, soundcloud: 1, youtube: 0 });
    expect(items).toEqual([
      {
        kind: 'liked',
        key: 'liked/liked',
        name: 'Liked songs',
        part: 'liked',
        from: null,
        count: 3,
        sources: [],
      },
      {
        kind: 'liked',
        key: 'liked/soundcloud',
        name: 'SoundCloud likes',
        part: 'soundcloud',
        from: 'soundcloud',
        count: 1,
        sources: ['soundcloud'],
      },
    ]);
  });

  it('returns an empty list when all counts are zero', () => {
    expect(likedItems({ lumen: 0, spotify: 0, soundcloud: 0, youtube: 0 })).toEqual([]);
  });

  it('populates sources for all service-backed liked lists', () => {
    const items = likedItems({ lumen: 1, spotify: 2, soundcloud: 3, youtube: 4 });
    expect(items.map((item) => item.key)).toEqual([
      'liked/liked',
      'liked/spotify',
      'liked/soundcloud',
      'liked/youtube',
    ]);
    expect(items.map((item) => item.sources)).toEqual([
      [],
      ['spotify'],
      ['soundcloud'],
      ['youtube'],
    ]);
  });
});

describe('playlistItems', () => {
  it('maps local and imported playlists into library items', () => {
    const items = playlistItems([
      makePlaylist(),
      makePlaylist({
        id: 'pl-2',
        name: 'Imported Mix',
        trackCount: 1,
        coverTrack: null,
        importedFrom: 'spotify',
      }),
    ]);

    expect(items).toEqual([
      {
        kind: 'playlists',
        key: 'pl-1',
        id: 'pl-1',
        name: 'Road Trip',
        count: 12,
        cover: 'track-1',
        from: null,
        sources: [],
      },
      {
        kind: 'playlists',
        key: 'pl-2',
        id: 'pl-2',
        name: 'Imported Mix',
        count: 1,
        cover: null,
        from: 'spotify',
        sources: ['spotify'],
      },
    ]);
  });
});

describe('artistItems', () => {
  it('maps artists with prefixed keys and preserves sources', () => {
    const items = artistItems([
      makeArtist({ name: 'Daft Punk', trackCount: 8, sources: ['youtube', 'soundcloud'] }),
    ]);

    expect(items).toEqual([
      {
        kind: 'artists',
        key: 'artist/Daft Punk',
        name: 'Daft Punk',
        count: 8,
        cover: 'track-9',
        sources: ['youtube', 'soundcloud'],
      },
    ]);
  });
});

describe('itemLine', () => {
  it('formats subtitle lines for artists, liked lists, local playlists, and imported playlists', () => {
    const [artist] = artistItems([makeArtist({ trackCount: 1 })]);
    const [liked] = likedItems({ lumen: 4, spotify: 0, soundcloud: 0, youtube: 0 });
    const [localPlaylist, importedPlaylist] = playlistItems([
      makePlaylist({ trackCount: 1, importedFrom: null }),
      makePlaylist({ id: 'pl-2', trackCount: 20, importedFrom: 'soundcloud' }),
    ]);

    expect(itemLine(artist)).toBe('Artist · 1 song');
    expect(itemLine(liked)).toBe('Liked songs · 4 songs');
    expect(itemLine(localPlaylist)).toBe('Playlist · 1 song');
    expect(itemLine(importedPlaylist)).toBe('Playlist · SoundCloud');
  });
});

describe('itemLabel', () => {
  it('formats accessible labels for each item kind', () => {
    const [artist] = artistItems([makeArtist({ name: 'Phoenix' })]);
    const [liked] = likedItems({ lumen: 1, spotify: 0, soundcloud: 0, youtube: 0 });
    const [localPlaylist, importedPlaylist] = playlistItems([
      makePlaylist({ name: 'Focus', importedFrom: null }),
      makePlaylist({ id: 'pl-2', name: 'Running', importedFrom: 'youtube' }),
    ]);

    expect(itemLabel(artist)).toBe('Phoenix, artist');
    expect(itemLabel(liked)).toBe('Liked songs, 1 song');
    expect(itemLabel(localPlaylist)).toBe('Focus, playlist');
    expect(itemLabel(importedPlaylist)).toBe(`Running, playlist from ${SOURCE_NAMES.youtube}`);
  });
});

describe('sortItems', () => {
  const base = playlistItems([
    makePlaylist({ id: '1', name: 'Track 10', trackCount: 5 }),
    makePlaylist({ id: '2', name: 'alpha', trackCount: 20 }),
    makePlaylist({ id: '3', name: 'Track 2', trackCount: 1 }),
  ]);

  it('exposes labels for all sort modes', () => {
    expect(Object.keys(SORT_NAMES)).toEqual(['added', 'newest', 'name', 'songs']);
  });

  it('returns the original array reference for added', () => {
    expect(sortItems(base, 'added')).toBe(base);
  });

  it('reverses order without mutating input for newest', () => {
    const sorted = sortItems(base, 'newest');
    expect(sorted.map((item) => item.id)).toEqual(['3', '2', '1']);
    expect(base.map((item) => item.id)).toEqual(['1', '2', '3']);
  });

  it('sorts case-insensitively and numerically for name', () => {
    const sorted = sortItems(base, 'name');
    expect(sorted.map((item) => item.name)).toEqual(['alpha', 'Track 2', 'Track 10']);
    expect(base.map((item) => item.id)).toEqual(['1', '2', '3']);
  });

  it('sorts by descending track count for songs without mutating input', () => {
    const sorted = sortItems(base, 'songs');
    expect(sorted.map((item) => item.id)).toEqual(['2', '1', '3']);
    expect(base.map((item) => item.id)).toEqual(['1', '2', '3']);
  });
});
