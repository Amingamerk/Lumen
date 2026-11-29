import type { SourceKind, SourceTag } from './ipc';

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
