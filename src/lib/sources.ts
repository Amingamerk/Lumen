import type { SourceKind, SourceTag, TrackRow } from './ipc';

export const SOURCE_NAMES: Record<SourceKind, string> = {
  youtube: 'YouTube\u00a0Music',
  soundcloud: 'SoundCloud',
  spotify: 'Spotify',
};

/** The short mark a source badge shows, as Rust writes it on a song. */
export const SOURCE_BADGES: Record<SourceKind, SourceTag['badge']> = {
  youtube: 'YT',
  soundcloud: 'SC',
  spotify: 'SP',
};

/**
 * Whether Spotify alone has the song. A Search result like that offers no radio;
 * an imported song that waits for its match does elsewhere.
 */
export function spotifyOnly(track: TrackRow): boolean {
  const streaming = track.sources.filter(({ unplayable }) => !unplayable);
  return streaming.length > 0 && streaming.every(({ source }) => source === 'spotify');
}

/**
 * The sources a song can play from now: Spotify while the playback account is
 * connected, the others unless Rust says no service streams the song.
 */
export function playableSources(track: TrackRow, spotifyConnected: boolean): SourceTag[] {
  return track.sources.filter(
    ({ source, unplayable }) =>
      !unplayable && (source === 'spotify' ? spotifyConnected : !track.unplayable),
  );
}
