import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { SourceKind, TrackRow, TrackSlice } from './types';

/** The song a review row, or a replacement search, offers. */
export interface Candidate {
  /** The service that has the song. */
  source: SourceKind;
  video: string;
  /** Empty for a match kept before Lumen noted what the song was called. */
  title: string;
  artists: string[];
  /** 0 when it is not known. */
  durationMs: number;
}

/** An imported song to look at: its doubtful match, or none when nothing matched it. */
export interface ReviewRow {
  track: TrackRow;
  candidate: Candidate | null;
}

/** Some consecutive rows of the review list: doubtful matches first. */
export interface ReviewSlice {
  total: number;
  offset: number;
  tracks: ReviewRow[];
}

// Updates of an import. Mirrors src-tauri/src/sources/import.rs.

/** What an update added or changed. */
export type UpdateChanges = { songs: number; playlists: number };

/** What every import says of updating it. */
export type UpdateStatus = {
  /** The run shown is an update, not an import. */
  update: boolean;
  /** An import has read the likes and left nothing unfinished, so it can be updated. */
  updatable: boolean;
  /** What the update changed, once it is done. */
  changes: UpdateChanges | null;
};

/** Shared import status shape for SoundCloud and YouTube Music. */
export type ServiceImportStatus = UpdateStatus & {
  /** Rises with every change, so an older one can be dropped. */
  revision: number;
  /** How many songs the imported list holds. */
  imported: number;
  /** How many likes/liked songs the latest import has read. */
  read: number;
  /** How far the playlists have come, once all of them are known. */
  playlists: { done: number; total: number } | null;
} & (
  | { state: 'idle' | 'importing' | 'paused' | 'done' }
  | { state: 'stopped'; message: string }
);

/** Where the import of the SoundCloud likes and playlists stands. */
export type SoundcloudImport = ServiceImportStatus;

/** Where the import of the YouTube Music liked songs and playlists stands. */
export type YoutubeImport = ServiceImportStatus;

// The Spotify import. Mirrors src-tauri/src/sources/spotify/service.rs.

/** Where the import of the Spotify liked songs and playlists stands. */
export type SpotifyImport = UpdateStatus & {
  /** Rises with every change, so an older one can be dropped. */
  revision: number;
  /** How many songs the imported list holds. */
  imported: number;
  /** How far down Spotify's list the latest import has read. */
  read: number;
  /** How many Spotify says its list holds, once it has said. */
  total: number | null;
  /** How far the playlists have come, once all of them are known. */
  playlists: { done: number; total: number } | null;
  /** A sign-in is stored with no import left to use it: matching may still need it. */
  signInKept: boolean;
} & (
  | { state: 'idle' | 'importing' | 'paused' | 'expired' | 'done' }
  | { state: 'coolingDown'; untilMs: number }
  | { state: 'stopped'; message: string }
);

// Matching imported songs. Mirrors src-tauri/src/matching/service.rs.

/** Where matching the imported songs to YouTube Music stands. */
export type Matching = {
  /** Rises with every change, so an older one can be dropped. */
  revision: number;
  matched: number;
  /** How many songs are imported. */
  total: number;
} & (
  | { state: 'idle' | 'matching' | 'done' }
  | { state: 'coolingDown'; untilMs: number }
  | { state: 'waiting'; message: string }
);

export interface ImportsBridge {
  getSoundcloudImport(): Promise<SoundcloudImport>;
  /** Up to `limit` imported liked songs from `offset`, in SoundCloud's order. */
  getSoundcloudSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Starts an import, or goes on with the unfinished one. */
  importFromSoundcloud(): Promise<void>;
  /** Updates the import with changes since the last run. */
  updateFromSoundcloud(): Promise<void>;
  /** Gives up on the import. The sign-in stays. */
  cancelSoundcloudImport(): Promise<void>;
  onSoundcloudImportChanged(handler: (status: SoundcloudImport) => void): Promise<() => void>;

  getYoutubeImport(): Promise<YoutubeImport>;
  /** Up to `limit` imported liked songs from `offset`, in YouTube Music's order. */
  getYoutubeSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Starts an import, or goes on with the unfinished one. */
  importFromYoutube(): Promise<void>;
  /** Updates the import with changes since the last run. */
  updateFromYoutube(): Promise<void>;
  /** Gives up on the import. The sign-in stays. */
  cancelYoutubeImport(): Promise<void>;
  onYoutubeImportChanged(handler: (status: YoutubeImport) => void): Promise<() => void>;

  getSpotifyImport(): Promise<SpotifyImport>;
  /** Up to `limit` imported songs from `offset`, in Spotify's order. */
  getSpotifySlice(offset: number, limit: number): Promise<TrackSlice>;
  /**
   * Goes on with an unfinished import, or opens the Spotify login window for a
   * new one. The outcome arrives as events.
   */
  importFromSpotify(): Promise<void>;
  /** Updates the import with changes since the last run. */
  updateFromSpotify(): Promise<void>;
  /** Gives up on the import and forgets the sign-in. */
  cancelSpotifyImport(): Promise<void>;
  onSpotifyImportChanged(handler: (status: SpotifyImport) => void): Promise<() => void>;

  getMatching(): Promise<Matching>;
  /** Goes on with matching after it stopped. The outcome arrives as events. */
  resumeMatching(): Promise<void>;
  onMatchingChanged(handler: (status: Matching) => void): Promise<() => void>;
  getReviewSlice(offset: number, limit: number): Promise<ReviewSlice>;
  /** Plays the candidate shown for the song, by itself: the queue is emptied. */
  playMatch(trackId: string, video: string): Promise<void>;
  /** Takes the candidate shown for the song as the right one. */
  acceptMatch(trackId: string, video: string): Promise<void>;
  /** The YouTube Music songs for a query, to replace a match with. */
  searchReplacements(query: string): Promise<Candidate[]>;
  /** Takes one of the songs the last search offered. */
  replaceMatch(trackId: string, video: string): Promise<void>;
  /** Drops the song's match: it stays on Spotify, and matching leaves it alone. */
  keepSpotifyMatch(trackId: string): Promise<void>;
  /** Plays the Spotify version of the song, by itself: the queue is emptied. */
  playSpotifyMatch(trackId: string): Promise<void>;
}

/** Must match the name in src-tauri/src/ipc/soundcloud.rs. */
const SOUNDCLOUD_IMPORT_CHANGED = 'soundcloud-import-changed';
/** Must match the name in src-tauri/src/ipc/youtube_import.rs. */
const YOUTUBE_IMPORT_CHANGED = 'youtube-import-changed';
/** Must match the name in src-tauri/src/ipc/spotify.rs. */
const SPOTIFY_IMPORT_CHANGED = 'spotify-import-changed';
/** Must match the name in src-tauri/src/ipc/matching.rs. */
const MATCHING_CHANGED = 'matching-changed';

export const importsBridge: ImportsBridge = {
  getSoundcloudImport: () => invoke<SoundcloudImport>('get_soundcloud_import'),
  getSoundcloudSlice: (offset, limit) =>
    invoke<TrackSlice>('get_soundcloud_slice', { offset, limit }),
  importFromSoundcloud: () => invoke('import_from_soundcloud'),
  updateFromSoundcloud: () => invoke('update_from_soundcloud'),
  cancelSoundcloudImport: () => invoke('cancel_soundcloud_import'),
  onSoundcloudImportChanged: (handler) =>
    listen<SoundcloudImport>(SOUNDCLOUD_IMPORT_CHANGED, (event) => handler(event.payload)),
  getYoutubeImport: () => invoke<YoutubeImport>('get_youtube_import'),
  getYoutubeSlice: (offset, limit) => invoke<TrackSlice>('get_youtube_slice', { offset, limit }),
  importFromYoutube: () => invoke('import_from_youtube'),
  updateFromYoutube: () => invoke('update_from_youtube'),
  cancelYoutubeImport: () => invoke('cancel_youtube_import'),
  onYoutubeImportChanged: (handler) =>
    listen<YoutubeImport>(YOUTUBE_IMPORT_CHANGED, (event) => handler(event.payload)),
  getSpotifyImport: () => invoke<SpotifyImport>('get_spotify_import'),
  getSpotifySlice: (offset, limit) =>
    invoke<TrackSlice>('get_spotify_slice', { offset, limit }),
  importFromSpotify: () => invoke('import_from_spotify'),
  updateFromSpotify: () => invoke('update_from_spotify'),
  cancelSpotifyImport: () => invoke('cancel_spotify_import'),
  onSpotifyImportChanged: (handler) =>
    listen<SpotifyImport>(SPOTIFY_IMPORT_CHANGED, (event) => handler(event.payload)),
  getMatching: () => invoke<Matching>('get_matching'),
  resumeMatching: () => invoke('resume_matching'),
  onMatchingChanged: (handler) =>
    listen<Matching>(MATCHING_CHANGED, (event) => handler(event.payload)),
  getReviewSlice: (offset, limit) =>
    invoke<ReviewSlice>('get_review_slice', { offset, limit }),
  playMatch: (trackId, video) => invoke('play_match', { trackId, video }),
  acceptMatch: (trackId, video) => invoke('accept_match', { trackId, video }),
  searchReplacements: (query) => invoke<Candidate[]>('search_replacements', { query }),
  replaceMatch: (trackId, video) => invoke('replace_match', { trackId, video }),
  keepSpotifyMatch: (trackId) => invoke('keep_spotify_match', { trackId }),
  playSpotifyMatch: (trackId) => invoke('play_spotify_match', { trackId }),
};
