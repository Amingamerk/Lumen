// Shared catalog and track types mirrored from src-tauri/src/catalog/.

export type SourceKind = 'youtube' | 'soundcloud' | 'spotify';

export interface SourceTag {
  source: SourceKind;
  badge: 'YT' | 'SC' | 'SP';
  /** The service has the song of a Search row and will not stream it: a badge only. */
  unplayable?: boolean;
}

/** A local playlist as the sidebar and its page show it. */
export interface PlaylistSummary {
  id: string;
  name: string;
  trackCount: number;
  /** The length of all its entries together. */
  durationMs: number;
  /** How many entries have no known length, so `durationMs` falls short. */
  withoutLength: number;
  /** What the cover is asked for under: the playlist's own picture, else a song's. */
  coverTrack: string | null;
  /**
   * The service it was imported from. Here it is edited like any playlist, and
   * nothing is sent back to the service.
   */
  importedFrom: SourceKind | null;
}

/** An imported playlist that was deleted, so no update brings it back. */
export interface IgnoredPlaylist {
  kind: SourceKind;
  /** The id the service knows it by. */
  remoteId: string;
  /** The name it had when it was deleted. */
  name: string;
  /** When it was deleted, in Unix milliseconds. */
  ignoredAt: number;
}

/** What pulling the new songs of one imported playlist did. */
export interface PullPlaylistResult {
  /** How many songs were new here and added at its end. */
  added: number;
  /**
   * Spotify has to be signed in again first: its login window is open, and the
   * playlist is pulled once the user is in.
   */
  signingIn: boolean;
}

/** Why a service will not stream a song: `refused` covers DRM and the rest. */
export type Unplayable = 'preview' | 'blocked' | 'refused' | 'gone';

export interface TrackRow {
  id: string;
  title: string;
  artists: string[];
  album: string | null;
  durationMs: number;
  /** Whether `lumen://art/` has a picture for this row. See `artUrl`. */
  hasArt: boolean;
  /** Set for a song that only Spotify has: it cannot be played until it is matched. */
  unmatched?: boolean;
  /** Why no service lets Lumen play the song, if none does. */
  unplayable?: Unplayable;
  sources: SourceTag[];
  /** When the song was put into the list, in Unix milliseconds, if that list knows. */
  addedAt?: number;
  /**
   * Its place in the whole list, counted from 0. Said only where the rows shown
   * are not the whole list.
   */
  position?: number;
}

/** Some consecutive rows of a Collection. The rest stay in Rust. */
export interface TrackSlice {
  total: number;
  /** The position of the first row asked for, counted from 0. */
  offset: number;
  tracks: TrackRow[];
}

/** Some consecutive rows of those a filter left of a list. */
export interface FoundSlice extends TrackSlice {
  tracks: (TrackRow & { position: number })[];
}
