import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { PlayList } from './player';
import type {
  IgnoredPlaylist,
  PullPlaylistResult,
  PlaylistSummary,
  SourceKind,
  TrackRow,
  TrackSlice,
  FoundSlice,
} from './types';

/** An artist of the songs kept. Mirrors src-tauri/src/library/artists.rs. */
export interface LibraryArtist {
  name: string;
  trackCount: number;
  /** The track whose picture stands for the artist. */
  coverTrack: string | null;
  sources: SourceKind[];
}

// Likes and history. Mirrors src-tauri/src/ipc/library.rs.

/** A song was liked or unliked. */
export interface LikesChanged {
  /** Rises with every library event, so an older one can be dropped. */
  revision: number;
  trackId: string;
  liked: boolean;
  likedCount: number;
}

/** A play started, so the songs played changed. */
export interface HistoryChanged {
  revision: number;
  /** How many different songs have been played. */
  playedCount: number;
}

/** What the Library view starts from. */
export interface LibrarySummary {
  /** The revision of the newest event this snapshot already includes. */
  revision: number;
  likedCount: number;
  playedCount: number;
  /** Why the library cannot be used, in words. Its file is left as it is. */
  problem: string | null;
}

// Cross-service listening statistics. Mirrors src-tauri/src/library/stats.rs.

export type StatsRange = 'week' | 'month' | 'all';

export interface ServiceStat {
  source: SourceKind;
  plays: number;
  listenedMs: number;
}

export interface TopTrackStat {
  track: TrackRow;
  plays: number;
  listenedMs: number;
}

export interface TopArtistStat {
  name: string;
  plays: number;
  listenedMs: number;
  coverTrack: string | null;
}

export interface ListeningStats {
  range: StatsRange;
  totalPlays: number;
  totalListenedMs: number;
  uniqueTracks: number;
  services: ServiceStat[];
  topTracks: TopTrackStat[];
  topArtists: TopArtistStat[];
}

// Local playlists. Mirrors src-tauri/src/ipc/playlists.rs.

/** Every playlist as it stands, after a change or as a starting point. */
export interface PlaylistsChanged {
  /** Rises with every library event, so an older one can be dropped. */
  revision: number;
  playlists: PlaylistSummary[];
  /** The playlist whose name or entries changed, if one did. */
  changed: string | null;
}

/** A like just taken away. */
export interface Unliked {
  /** The number to undo it by. It rises with every unlike. */
  removal: number;
  title: string;
}

export interface LibraryBridge {
  /** The artists of the songs liked, in a playlist or imported, by name. */
  getLibraryArtists(): Promise<LibraryArtist[]>;
  getLibrarySummary(): Promise<LibrarySummary>;
  // The answer to each of these arrives as an event.
  likeTrack(trackId: string): Promise<void>;
  /** `null` when the song was not liked. */
  unlikeTrack(trackId: string): Promise<Unliked | null>;
  /** Puts the latest unlike back; one already undone or replaced does nothing. */
  undoUnlike(removal: number): Promise<void>;
  /** Which of these songs are liked. */
  getLikedIds(trackIds: string[]): Promise<string[]>;
  /** Up to `limit` liked songs from `offset`, the newest like first. */
  getLikedSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Up to `limit` played songs from `offset`, the one played last first. */
  getRecentSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Cross-service listening statistics aggregated in SQLite. */
  getListeningStats(range: StatsRange): Promise<ListeningStats>;
  /** Session-only private listening mode (resets to false on launch). */
  getPrivateSession(): Promise<boolean>;
  setPrivateSession(enabled: boolean): Promise<boolean>;
  onPrivateSessionChanged(handler: (enabled: boolean) => void): Promise<() => void>;
  /**
   * Queues a whole list and plays from one of its rows, named by its place and
   * its song. The answer arrives as an event.
   */
  playList(list: PlayList, position: number, trackId: string, source?: SourceKind): Promise<void>;
  onLikesChanged(handler: (change: LikesChanged) => void): Promise<() => void>;
  onHistoryChanged(handler: (change: HistoryChanged) => void): Promise<() => void>;

  getPlaylists(): Promise<PlaylistsChanged>;
  /** Up to `limit` entries of a playlist from `offset`, in its order. */
  getPlaylistSlice(id: string, offset: number, limit: number): Promise<TrackSlice>;
  /**
   * Up to `limit` from `offset` of the entries whose title, artist or album
   * holds every word of `text`, each with its place in the playlist.
   */
  findInPlaylist(id: string, text: string, offset: number, limit: number): Promise<FoundSlice>;
  // The answer to each of these arrives as an event.
  createPlaylist(name: string): Promise<PlaylistSummary>;
  /**
   * Makes a playlist of the current song and what comes next. Rust takes the
   * songs from its Queue.
   */
  saveQueueAsPlaylist(name: string): Promise<PlaylistSummary>;
  renamePlaylist(id: string, name: string): Promise<void>;
  deletePlaylist(id: string): Promise<void>;
  /**
   * Reads the playlist again at its service and adds only the songs it does not
   * hold. Nothing is ever taken out. Answers once it is done.
   */
  pullPlaylistUpdates(id: string): Promise<PullPlaylistResult>;
  addToPlaylist(id: string, trackId: string): Promise<void>;
  /**
   * Takes out the entry at `position`, if it still holds the song. The number to
   * undo it by, or `null` when nothing was taken out.
   */
  removeFromPlaylist(id: string, position: number, trackId: string): Promise<number | null>;
  /** Puts the latest removal back; one already undone or replaced does nothing. */
  undoPlaylistRemoval(removal: number): Promise<void>;
  /** Moves the entry at `from` to the place `to`, if it still holds the song. */
  movePlaylistEntry(id: string, from: number, to: number, trackId: string): Promise<void>;
  /** Hides a playlist from the sidebar, Library, Home and Discover, or shows it again. */
  setPlaylistHidden(id: string, hidden: boolean): Promise<void>;
  /** The playlists that are hidden. */
  getHiddenPlaylists(): Promise<PlaylistSummary[]>;
  /** The imported playlists that were deleted and so are skipped by updates. */
  getIgnoredPlaylists(): Promise<IgnoredPlaylist[]>;
  /** Lets the next update import a deleted playlist again. */
  unignorePlaylist(kind: SourceKind, remoteId: string): Promise<void>;
  onPlaylistsChanged(handler: (change: PlaylistsChanged) => void): Promise<() => void>;
  /**
   * The dominant colour of a track's cover as `#rrggbb`, by the id its picture
   * is shown by. `null` until that picture has been loaded once.
   */
  getArtworkColor(trackId: string): Promise<string | null>;
}

/** Must match the names in src-tauri/src/ipc/library.rs. */
const LIKES_CHANGED = 'likes-changed';
const HISTORY_CHANGED = 'history-changed';
/** Must match the name in src-tauri/src/ipc/private_session.rs. */
const PRIVATE_SESSION_CHANGED = 'private-session-changed';
/** Must match the name in src-tauri/src/ipc/playlists.rs. */
const PLAYLISTS_CHANGED = 'playlists-changed';

export const libraryBridge: LibraryBridge = {
  getLibraryArtists: () => invoke<LibraryArtist[]>('get_library_artists'),
  getLibrarySummary: () => invoke<LibrarySummary>('get_library_summary'),
  likeTrack: (trackId) => invoke('like_track', { trackId }),
  unlikeTrack: (trackId) => invoke('unlike_track', { trackId }),
  undoUnlike: (removal) => invoke('undo_unlike', { removal }),
  getLikedIds: (trackIds) => invoke<string[]>('get_liked_ids', { trackIds }),
  getLikedSlice: (offset, limit) => invoke<TrackSlice>('get_liked_slice', { offset, limit }),
  getRecentSlice: (offset, limit) => invoke<TrackSlice>('get_recent_slice', { offset, limit }),
  getListeningStats: (range) => invoke<ListeningStats>('get_listening_stats', { range }),
  getPrivateSession: () => invoke<boolean>('get_private_session'),
  setPrivateSession: (enabled) => invoke<boolean>('set_private_session', { enabled }),
  onPrivateSessionChanged: (handler) =>
    listen<boolean>(PRIVATE_SESSION_CHANGED, (event) => handler(event.payload)),
  playList: (list, position, trackId, source) =>
    invoke('play_list', { list, position, trackId, source }),
  onLikesChanged: (handler) =>
    listen<LikesChanged>(LIKES_CHANGED, (event) => handler(event.payload)),
  onHistoryChanged: (handler) =>
    listen<HistoryChanged>(HISTORY_CHANGED, (event) => handler(event.payload)),
  getPlaylists: () => invoke<PlaylistsChanged>('get_playlists'),
  getArtworkColor: (trackId) => invoke<string | null>('get_artwork_color', { trackId }),
  getPlaylistSlice: (id, offset, limit) =>
    invoke<TrackSlice>('get_playlist_slice', { id, offset, limit }),
  findInPlaylist: (id, text, offset, limit) =>
    invoke<FoundSlice>('find_in_playlist', { id, text, offset, limit }),
  createPlaylist: (name) => invoke<PlaylistSummary>('create_playlist', { name }),
  saveQueueAsPlaylist: (name) =>
    invoke<PlaylistSummary>('save_queue_as_playlist', { name }),
  renamePlaylist: (id, name) => invoke('rename_playlist', { id, name }),
  deletePlaylist: (id) => invoke('delete_playlist', { id }),
  pullPlaylistUpdates: (id) => invoke<PullPlaylistResult>('pull_playlist_updates', { id }),
  addToPlaylist: (id, trackId) => invoke('add_to_playlist', { id, trackId }),
  removeFromPlaylist: (id, position, trackId) =>
    invoke('remove_from_playlist', { id, position, trackId }),
  undoPlaylistRemoval: (removal) => invoke('undo_playlist_removal', { removal }),
  movePlaylistEntry: (id, from, to, trackId) =>
    invoke('move_playlist_entry', { id, from, to, trackId }),
  setPlaylistHidden: (id, hidden) => invoke('set_playlist_hidden', { id, hidden }),
  getHiddenPlaylists: () => invoke<PlaylistSummary[]>('get_hidden_playlists'),
  getIgnoredPlaylists: () => invoke<IgnoredPlaylist[]>('get_ignored_playlists'),
  unignorePlaylist: (kind, remoteId) => invoke('unignore_playlist', { kind, remoteId }),
  onPlaylistsChanged: (handler) =>
    listen<PlaylistsChanged>(PLAYLISTS_CHANGED, (event) => handler(event.payload)),
};
