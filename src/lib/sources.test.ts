import { describe, expect, it } from 'vitest';
import type { TrackRow } from './ipc';
import { SOURCE_BADGES, SOURCE_NAMES, playableSources, spotifyOnly } from './sources';

function makeTrack(overrides: Partial<TrackRow> = {}): TrackRow {
  return {
    id: 't1',
    title: 'Track',
    artists: ['Artist'],
    album: null,
    durationMs: 180_000,
    hasArt: false,
    sources: [{ source: 'youtube', badge: 'YT' }],
    ...overrides,
  };
}

describe('sources constants', () => {
  it('maps every source kind to its display name and badge', () => {
    expect(SOURCE_NAMES.youtube).toBe('YouTube\u00a0Music');
    expect(SOURCE_NAMES.soundcloud).toBe('SoundCloud');
    expect(SOURCE_NAMES.spotify).toBe('Spotify');
    expect(SOURCE_BADGES).toEqual({ youtube: 'YT', soundcloud: 'SC', spotify: 'SP' });
  });
});

describe('spotifyOnly', () => {
  it('returns true only when all playable source tags are Spotify', () => {
    expect(spotifyOnly(makeTrack({ sources: [{ source: 'spotify', badge: 'SP' }] }))).toBe(true);
    expect(
      spotifyOnly(
        makeTrack({
          sources: [
            { source: 'spotify', badge: 'SP' },
            { source: 'youtube', badge: 'YT', unplayable: true },
          ],
        }),
      ),
    ).toBe(true);
    expect(
      spotifyOnly(
        makeTrack({
          sources: [
            { source: 'spotify', badge: 'SP' },
            { source: 'youtube', badge: 'YT' },
          ],
        }),
      ),
    ).toBe(false);
    expect(
      spotifyOnly(makeTrack({ sources: [{ source: 'spotify', badge: 'SP', unplayable: true }] })),
    ).toBe(false);
  });
});

describe('playableSources', () => {
  it('filters Spotify by connection state and non-Spotify by track.unplayable', () => {
    const track = makeTrack({
      sources: [
        { source: 'spotify', badge: 'SP' },
        { source: 'youtube', badge: 'YT' },
        { source: 'soundcloud', badge: 'SC', unplayable: true },
      ],
    });

    expect(playableSources(track, true).map((s) => s.source)).toEqual(['spotify', 'youtube']);
    expect(playableSources(track, false).map((s) => s.source)).toEqual(['youtube']);

    const unplayableTrack = { ...track, unplayable: 'blocked' as const };
    expect(playableSources(unplayableTrack, true).map((s) => s.source)).toEqual(['spotify']);
    expect(playableSources(unplayableTrack, false)).toEqual([]);
  });
});
