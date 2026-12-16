// The only door to Rust. Types mirror src-tauri/src/state/ and src-tauri/src/catalog/.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { libraryBridge } from './library';
import { playerBridge } from './player';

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
  /** The service it was imported from. Such a playlist is read-only here, apart
   * from deleting it. */
  importedFrom: SourceKind | null;
}

/** A playlist or album as a card or a page header shows it. */
export interface CollectionSummary extends SourceTag {
  id: string;
  kind: 'playlist' | 'album';
  title: string;
  /** A playlist's description, or an album's artists. */
  subtitle: string;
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
}

/** Some consecutive rows of a Collection. The rest stay in Rust. */
export interface TrackSlice {
  total: number;
  /** The position of the first row asked for, counted from 0. */
  offset: number;
  tracks: TrackRow[];
}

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

/** One compact tile at the top of Home. */
export type QuickPick =
  | { kind: 'playlist'; playlist: PlaylistSummary }
  | { kind: 'song'; track: TrackRow };

/** The shelves on Home, each bounded. A shelf with nothing is empty. */
export interface HomeView {
  /** The source these shelves are filtered by, or `null` for all of them. */
  source: SourceKind | null;
  /** Playlists played lately, then songs played lately: eight at most. */
  quick: QuickPick[];
  /** Songs played, the latest first, each once. */
  recent: TrackRow[];
  /** Liked songs, the newest like first. */
  liked: TrackRow[];
  playlists: PlaylistSummary[];
}

/** Home's recommendation rows. A row with nothing to show is empty, or `null`. */
export interface HomeRecs {
  /** Songs from the radio of a song played lately, named by `seed`, its title. */
  because: { seed: string; tracks: TrackRow[] } | null;
  /** Songs by artists the user likes or finishes often. */
  more: TrackRow[];
  /** Liked or often-played songs not played for a month. */
  rediscover: TrackRow[];
}

export type SourceFilter = 'all' | 'youtube' | 'soundcloud' | 'spotify';

/** The type chip: which kind of result a live search asks for. */
export type SearchKind = 'all' | 'songs' | 'albums' | 'artists' | 'playlists';

export type HitKind = 'song' | 'album' | 'artist' | 'playlist';

/** An album, artist or playlist a search found. Its picture is at `artUrl(id, size)`. */
export interface HitRow {
  id: string;
  kind: HitKind;
  title: string;
  /** The artists of an album or song, or the author of a playlist. */
  by: string[];
  /** What else the service said, such as an album's year or a playlist's size. */
  detail: string | null;
  hasArt: boolean;
  /** Whether a page of its songs can be opened. A hit that cannot is not pressable. */
  openable: boolean;
}

/** Where an opened page stands. */
export type HitPageStatus = 'loading' | 'ready' | 'empty' | 'offline' | 'unexpected' | 'blocked';

/** The page of an album, artist or playlist that a search hit opened. */
export interface HitPage {
  hit: HitRow;
  status: HitPageStatus;
  tracks: TrackRow[];
}

/** The best match with the songs that play from its card. */
export interface TopView {
  best: HitRow;
  songs: TrackRow[];
}

export type SearchStatus =
  | 'idle'
  | 'loading'
  | 'results'
  | 'noResults'
  | 'offline'
  | 'unexpected'
  | 'blocked'
  | 'paused'
  | 'changed';

/** A search and what Rust found for it. */
export interface SearchView {
  /** Grows with every change. */
  revision: number;
  /** The query last submitted. */
  query: string;
  filter: SourceFilter;
  /** The type chip. */
  kind: SearchKind;
  status: SearchStatus;
  /** Where each service stands; `idle` when it is not part of this search. */
  youtube: SearchStatus;
  soundcloud: SearchStatus;
  spotify: SearchStatus;
  top: TopView | null;
  tracks: TrackRow[];
  albums: HitRow[];
  artists: HitRow[];
  playlists: HitRow[];
}

export type Route =
  | { view: 'home' }
  | { view: 'search' }
  | { view: 'library' }
  | { view: 'settings' }
  | { view: 'playlist'; id: string }
  /** The page a search hit opened. */
  | { view: 'hit'; id: string };

export interface NavigationState {
  route: Route;
  queueOpen: boolean;
  /** Whether there is an earlier place to go back to. */
  canGoBack: boolean;
  canGoForward: boolean;
  revision: number;
}

/** How wide the side panels are, in CSS pixels. Mirrors src-tauri/src/library/panels.rs. */
export interface PanelWidths {
  left: number;
  right: number;
}

/** An artist of the songs kept. Mirrors src-tauri/src/library/artists.rs. */
export interface LibraryArtist {
  name: string;
  trackCount: number;
  /** The track whose picture stands for the artist. */
  coverTrack: string | null;
  sources: SourceKind[];
}

export interface AppSnapshot {
  navigation: NavigationState;
}

/** Versions known locally, with no sidecar process started to read them. */
export interface AboutInfo {
  lumenVersion: string;
  ytdlpVersion: string;
  ytdlpSource: 'bundled' | 'updated';
  ytdlpUpdateRejected: boolean;
  denoVersion?: string;
  licensesAvailable: boolean;
}

/** A release newer than the running app. Mirrors src-tauri/src/release. */
export interface AvailableUpdate {
  version: string;
}

// Playback. Mirrors src-tauri/src/audio/state.rs.

export type PlaybackStatus =
  | 'idle'
  | 'loading'
  | 'playing'
  | 'paused'
  | 'reconnecting'
  | 'ended'
  | 'error';

/** The current Queue entry. */
export interface NowPlaying {
  key: number;
  track: TrackRow;
  /** Whether the Recommender picked it. */
  autoplay: boolean;
  /** Played by itself, outside the Queue: it plays from its one source. */
  alone: boolean;
}

/** What repeats when the Queue, or a song, runs out. */
export type RepeatMode = 'off' | 'all' | 'one';

/** Everything about playback but the Queue's rows. */
export interface PlayerState {
  revision: number;
  status: PlaybackStatus;
  current: NowPlaying | null;
  /** The service whose audio is loaded: none while it loads, or for a file. */
  service: SourceKind | null;
  positionMs: number;
  durationMs: number;
  /** From 0 to 100. */
  volume: number;
  canNext: boolean;
  canPrevious: boolean;
  /** How many entries come after the current one. */
  upcoming: number;
  /** How many entries came before it. */
  history: number;
  queueRevision: number;
  shuffle: boolean;
  repeat: RepeatMode;
  /** Why playback failed, in words for the user. Set in the error state only. */
  error: string | null;
  /** The latest queued song that could not be played and was passed over. */
  skipped: Skipped | null;
}

/** Said of a queued song: skipped, or moved from a web player to its match. */
export interface Skipped {
  /** The Queue entry it is of, so it is said once. */
  key: number;
  message: string;
}

/** The clock moving on. It belongs to the state with the same revision. */
export interface PlayerPosition {
  revision: number;
  positionMs: number;
}

/** A list of the library that plays through the Queue. */
export type PlayList =
  | { kind: 'playlist'; id: string }
  | { kind: 'liked' }
  | { kind: 'recent' }
  | { kind: 'spotify' }
  | { kind: 'soundcloud' }
  | { kind: 'youtube' }
  /** One of Home's recommendation rows, by the songs it shows. */
  | { kind: 'row'; ids: string[] };

/** Where a queued song goes: right after the playing one, or after what is queued. */
export type QueuePlacement = 'next' | 'last';

export interface QueueItem {
  key: number;
  track: TrackRow;
  autoplay: boolean;
}

/** Some consecutive upcoming entries, or played ones with the latest first. */
export interface QueueSlice {
  queueRevision: number;
  offset: number;
  total: number;
  items: QueueItem[];
}

// The account. Mirrors src-tauri/src/sources/youtube/account.rs. The webview
// never learns more about the session than this.

export type AccountStatus = 'connected' | 'expired' | 'disconnected';

// The gate and the session check. Mirrors
// src-tauri/src/sources/youtube/service.rs.

export type PauseReason =
  | 'botCheck'
  | 'repeatedFailures'
  | 'stateUnreadable'
  | 'stateUnwritable'
  | 'expiryUnsaved';

/** Whether YouTube requests may go out. */
export type GateView =
  | { state: 'ready' }
  | { state: 'coolingDown'; untilMs: number }
  | { state: 'paused'; reason: PauseReason };

/** Whether the stored session has been seen to work. */
export type SessionCheck = 'unchecked' | 'checking' | 'verified' | 'offline' | 'unexpected';

export interface ServiceStatus {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  gate: GateView;
  check: SessionCheck;
}

// The SoundCloud account. Mirrors
// src-tauri/src/sources/soundcloud/service/. The webview never learns more
// about the session than this.

export interface SoundcloudStatus {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  account: AccountStatus;
  /** Who is signed in, once SoundCloud has said. */
  name: string | null;
  /** Whether the sign-in is being checked. */
  checking: boolean;
  /** Why the latest check or sign-in failed. */
  problem: string | null;
  gate: GateView;
}

// The Spotify playback account. Mirrors
// src-tauri/src/sources/spotify/playback.rs. The webview never learns more
// about the session than this.

export interface SpotifyPlayback {
  /** Rises with every change, so an older answer can be dropped. */
  revision: number;
  connected: boolean;
  /** Why the latest login came to nothing, if there is something to say. */
  problem: string | null;
  /** Why no song can start for now. Mirrors web_player/gate.rs. */
  paused: SpotifyPause | null;
}

export type SpotifyPause =
  /** A cool-down, in Unix milliseconds. */
  | { kind: 'until'; untilMs: number }
  /** Until the playback account signs in again. */
  | { kind: 'login' }
  /** The pacing history cannot be read or written. */
  | { kind: 'history' };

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

// Local playlists. Mirrors src-tauri/src/ipc/playlists.rs.

/** Every playlist as it stands, after a change or as a starting point. */
export interface PlaylistsChanged {
  /** Rises with every library event, so an older one can be dropped. */
  revision: number;
  playlists: PlaylistSummary[];
  /** The playlist whose name or entries changed, if one did. */
  changed: string | null;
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

// The SoundCloud import. Mirrors src-tauri/src/sources/import.rs.

/** Where the import of the SoundCloud likes and playlists stands. */
export type SoundcloudImport = UpdateStatus & {
  /** Rises with every change, so an older one can be dropped. */
  revision: number;
  /** How many songs the imported list holds. */
  imported: number;
  /** How many likes the latest import has read. */
  read: number;
  /** How far the playlists have come, once all of them are known. */
  playlists: { done: number; total: number } | null;
} & (
  | { state: 'idle' | 'importing' | 'paused' | 'done' }
  | { state: 'stopped'; message: string }
);

// The YouTube Music import. Mirrors src-tauri/src/sources/import.rs.

/** Where the import of the YouTube Music liked songs and playlists stands. */
export type YoutubeImport = UpdateStatus & {
  /** Rises with every change, so an older one can be dropped. */
  revision: number;
  /** How many songs the imported list holds. */
  imported: number;
  /** How many liked songs the latest import has read. */
  read: number;
  /** How far the playlists have come, once all of them are known. */
  playlists: { done: number; total: number } | null;
} & (
  | { state: 'idle' | 'importing' | 'paused' | 'done' }
  | { state: 'stopped'; message: string }
);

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

export interface DisconnectFailure {
  service: string;
  message: string;
}

export interface Bridge {
  /** Whether the library panel is a rail of icons. */
  getSidebarCollapsed(): Promise<boolean>;
  setSidebarCollapsed(collapsed: boolean): Promise<boolean>;
  /** The artists of the songs liked, in a playlist or imported, by name. */
  getLibraryArtists(): Promise<LibraryArtist[]>;
  getAppState(): Promise<AppSnapshot>;
  navigate(route: Route): Promise<void>;
  // Rust keeps the route history; the new route arrives as a navigation event.
  goBack(): Promise<void>;
  goForward(): Promise<void>;
  getPanelWidths(): Promise<PanelWidths>;
  /** Answers with the widths Rust kept, brought inside each panel's range. */
  setPanelWidths(widths: PanelWidths): Promise<PanelWidths>;
  getHome(source: SourceKind | null): Promise<HomeView>;
  /** Builds the recommendation rows from what the library holds. Sends nothing to a service. */
  getHomeRecs(): Promise<HomeRecs>;
  /** The search Rust remembers, with its results. */
  getSearch(): Promise<SearchView>;
  /** The only thing that sends a search. The outcome arrives as events. */
  submitSearch(query: string, filter: SourceFilter): Promise<void>;
  /** Switches the chip. Sends nothing to a service. The outcome arrives as an event. */
  setSearchFilter(filter: SourceFilter): Promise<void>;
  /**
   * A type chip. Rust shows what that chip already found or makes its one
   * request; the outcome arrives as events.
   */
  setSearchKind(kind: SearchKind): Promise<void>;
  /**
   * The page of the hit the Hit route shows, with its songs, from what Rust holds or from one
   * request to the service, which only Rust makes.
   */
  getHitPage(id: string, retry: boolean): Promise<HitPage>;
  onSearchChanged(handler: (view: SearchView) => void): Promise<() => void>;
  /** Resolves with a function that stops listening. */
  onNavigationChanged(handler: (navigation: NavigationState) => void): Promise<() => void>;

  getPlayerState(): Promise<PlayerState>;
  /** Up to `limit` upcoming entries, starting at `offset`. */
  getQueue(offset: number, limit: number): Promise<QueueSlice>;
  /** Up to `limit` entries played before the current one, the latest first. */
  getQueueHistory(offset: number, limit: number): Promise<QueueSlice>;
  // The answer to each of these arrives as an event.
  /** Without a `source`, the row plays from its usual one. */
  playSearchResult(trackId: string, source?: SourceKind): Promise<void>;
  /**
   * Plays a song of the hit page `id` with the page's songs as the Queue, or those of one
   * `album` on it. `position` is the row among those songs, `trackId` the song it shows.
   */
  playHitPage(id: string, position: number, trackId: string, source?: SourceKind, album?: string): Promise<void>;
  togglePlay(): Promise<void>;
  /** Goes on with the current song from another of its sources. */
  switchSource(source: SourceKind): Promise<void>;
  nextTrack(): Promise<void>;
  previousTrack(): Promise<void>;
  seek(positionMs: number): Promise<void>;
  seekBy(deltaMs: number): Promise<void>;
  setVolume(volume: number): Promise<void>;
  changeVolume(delta: number): Promise<void>;
  moveQueueEntry(key: number, before: number | null): Promise<void>;
  /** Adds a song to the Queue; nothing is asked of any service. */
  queueTrack(trackId: string, placement: QueuePlacement): Promise<void>;
  /**
   * Plays the song, or lets it play on, and fills the Queue with a radio from
   * it. Answers once the songs are queued, with what to tell the user, if
   * anything.
   */
  startRadio(trackId: string): Promise<string | null>;
  /**
   * Plays a queue entry now. An upcoming one passes over those before it; a played
   * one plays again, and everything after it stays queued.
   */
  jumpToQueueEntry(key: number): Promise<void>;
  /** Takes one upcoming entry out. The playing one is refused. */
  removeQueueEntry(key: number): Promise<void>;
  /** Drops every upcoming entry. The playing song carries on. */
  clearQueue(): Promise<void>;
  toggleShuffle(): Promise<void>;
  /** Off, all, one, and off again. */
  cycleRepeat(): Promise<void>;
  toggleQueue(): Promise<void>;
  onPlayerChanged(handler: (state: PlayerState) => void): Promise<() => void>;
  onPlayerPosition(handler: (position: PlayerPosition) => void): Promise<() => void>;
  /** Lumen left a Spotify song for its match because Spotify's player showed an ad. */
  onSpotifyAdSkipped(handler: () => void): Promise<() => void>;

  getLibrarySummary(): Promise<LibrarySummary>;
  // The answer to each of these arrives as an event.
  likeTrack(trackId: string): Promise<void>;
  unlikeTrack(trackId: string): Promise<void>;
  /** Which of these songs are liked. */
  getLikedIds(trackIds: string[]): Promise<string[]>;
  /** Up to `limit` liked songs from `offset`, the newest like first. */
  getLikedSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Up to `limit` played songs from `offset`, the one played last first. */
  getRecentSlice(offset: number, limit: number): Promise<TrackSlice>;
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
  // The answer to each of these arrives as an event.
  createPlaylist(name: string): Promise<PlaylistSummary>;
  renamePlaylist(id: string, name: string): Promise<void>;
  deletePlaylist(id: string): Promise<void>;
  addToPlaylist(id: string, trackId: string): Promise<void>;
  /** Takes out the entry at `position`, if it still holds the song. */
  removeFromPlaylist(id: string, position: number, trackId: string): Promise<void>;
  onPlaylistsChanged(handler: (change: PlaylistsChanged) => void): Promise<() => void>;

  getAccountStatus(): Promise<AccountStatus>;
  /** Opens the sign-in window, or focuses it. The outcome arrives as an event. */
  signIn(): Promise<void>;
  disconnect(): Promise<void>;
  disconnectAllServices(): Promise<DisconnectFailure[]>;
  onAccountChanged(handler: (status: AccountStatus) => void): Promise<() => void>;
  /** Why a sign-in window could not be read or its session saved. */
  onSignInFailed(handler: (reason: string) => void): Promise<() => void>;

  getYoutubeStatus(): Promise<ServiceStatus>;
  /** Ends a pause. Sends nothing to YouTube. The outcome arrives as an event. */
  resumeYoutube(): Promise<void>;
  onYoutubeStatusChanged(handler: (status: ServiceStatus) => void): Promise<() => void>;

  /** The versions Lumen uses and whether bundled licence notices are available. */
  getAboutInfo(): Promise<AboutInfo>;
  /** A plain-text report for bug reports: versions, service states and the log's end. */
  getDiagnostics(): Promise<string>;
  /** Shows the bundled third-party licences folder in Explorer. */
  openLicensesFolder(): Promise<void>;
  /** Whether Rust keeps the bundled yt-dlp current from its GitHub releases. */
  getYtdlpAutoUpdate(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setYtdlpAutoUpdate(enabled: boolean): Promise<boolean>;
  /** Whether closing the window keeps Lumen playing in the tray. */
  getCloseToTray(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setCloseToTray(enabled: boolean): Promise<boolean>;
  /** Whether the window is the mini player. It never is at launch. */
  getMiniPlayer(): Promise<boolean>;
  /** Turns the window into the mini player or back. Answers with the mode as it now is. */
  setMiniPlayer(on: boolean): Promise<boolean>;
  /** Moves the mini player with the mouse, from a press on its background. */
  dragMiniPlayer(): Promise<void>;
  /** The window became the mini player (`true`) or the normal window again. */
  onMiniPlayerChanged(handler: (on: boolean) => void): Promise<() => void>;

  /** The newer release found before anyone listened, else `null`. */
  getAvailableUpdate(): Promise<AvailableUpdate | null>;
  /** Rust found a newer release. */
  onUpdateAvailable(handler: (update: AvailableUpdate) => void): Promise<() => void>;
  /** Opens that release's page in the default browser. */
  openReleasePage(): Promise<void>;

  /** Copies the library now. Answers with the file name of the copy. */
  backUpLibrary(): Promise<string>;
  /** Shows the folder of library backups in Explorer. */
  openBackupsFolder(): Promise<void>;
  /** The reason a backup failed while nobody was listening, once; else `null`. */
  takeBackupProblem(): Promise<string | null>;
  /** A backup made in the background failed; the reason is in words. */
  onBackupFailed(handler: (reason: string) => void): Promise<() => void>;
  /** Shows the folder with Lumen's log files in the file explorer. */
  openLogsFolder(): Promise<void>;

  /**
   * The dominant colour of a track's cover as `#rrggbb`, by the id its picture
   * is shown by. `null` until that picture has been loaded once.
   */
  getArtworkColor(trackId: string): Promise<string | null>;

  getSoundcloudStatus(): Promise<SoundcloudStatus>;
  /** Opens the SoundCloud login window, or focuses it. The outcome arrives as events. */
  connectSoundcloud(): Promise<void>;
  /** Forgets the SoundCloud sign-in. */
  disconnectSoundcloud(): Promise<void>;
  /** Asks SoundCloud once more who is signed in. */
  checkSoundcloud(): Promise<void>;
  /** Ends a pause. Sends nothing to SoundCloud. */
  resumeSoundcloud(): Promise<void>;
  onSoundcloudChanged(handler: (status: SoundcloudStatus) => void): Promise<() => void>;

  getSoundcloudImport(): Promise<SoundcloudImport>;
  /** Up to `limit` imported liked songs from `offset`, in SoundCloud's order. */
  getSoundcloudSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Starts an import, or goes on with the unfinished one. */
  importFromSoundcloud(): Promise<void>;
  /** Gives up on the import. The sign-in stays. */
  updateFromSoundcloud(): Promise<void>;
  cancelSoundcloudImport(): Promise<void>;
  onSoundcloudImportChanged(handler: (status: SoundcloudImport) => void): Promise<() => void>;

  getYoutubeImport(): Promise<YoutubeImport>;
  /** Up to `limit` imported liked songs from `offset`, in YouTube Music's order. */
  getYoutubeSlice(offset: number, limit: number): Promise<TrackSlice>;
  /** Starts an import, or goes on with the unfinished one. */
  importFromYoutube(): Promise<void>;
  /** Gives up on the import. The sign-in stays. */
  updateFromYoutube(): Promise<void>;
  cancelYoutubeImport(): Promise<void>;
  onYoutubeImportChanged(handler: (status: YoutubeImport) => void): Promise<() => void>;

  getSpotifyPlayback(): Promise<SpotifyPlayback>;
  /** Whether Spotify songs may play through Spotify's web player. */
  getSpotifyWebPlayback(): Promise<boolean>;
  /** Turns that on or off. Answers with the switch as Rust kept it. */
  setSpotifyWebPlayback(enabled: boolean): Promise<boolean>;
  onSpotifyWebPlaybackChanged(handler: (enabled: boolean) => void): Promise<() => void>;
  /**
   * Opens the login window of the separate playback account, or focuses it. The
   * outcome arrives as events.
   */
  connectSpotifyPlayback(): Promise<void>;
  /** Forgets the playback account. */
  disconnectSpotifyPlayback(): Promise<void>;
  onSpotifyPlaybackChanged(handler: (status: SpotifyPlayback) => void): Promise<() => void>;

  getSpotifyImport(): Promise<SpotifyImport>;
  /** Up to `limit` imported songs from `offset`, in Spotify's order. */
  getSpotifySlice(offset: number, limit: number): Promise<TrackSlice>;
  /**
   * Goes on with an unfinished import, or opens the Spotify login window for a
   * new one. The outcome arrives as events.
   */
  importFromSpotify(): Promise<void>;
  /** Gives up on the import and forgets the sign-in. */
  updateFromSpotify(): Promise<void>;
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

/** Must match NAVIGATION_CHANGED in src-tauri/src/ipc/mod.rs. */
const NAVIGATION_CHANGED = 'navigation-changed';
/** Must match MINI_PLAYER_CHANGED in src-tauri/src/ipc/mini.rs. */
const MINI_PLAYER_CHANGED = 'mini-player-changed';
/** Must match the name in src-tauri/src/ipc/search.rs. */
const SEARCH_CHANGED = 'search-changed';

export const tauriBridge: Bridge = {
  getAppState: () => invoke<AppSnapshot>('get_app_state'),
  navigate: (route) => invoke('navigate', { route }),
  goBack: () => invoke('go_back'),
  goForward: () => invoke('go_forward'),
  getPanelWidths: () => invoke<PanelWidths>('get_panel_widths'),
  setPanelWidths: (widths) => invoke<PanelWidths>('set_panel_widths', { widths }),
  getHome: (source) => invoke<HomeView>('get_home', { source }),
  getSidebarCollapsed: () => invoke<boolean>('get_sidebar_collapsed'),
  setSidebarCollapsed: (collapsed) => invoke<boolean>('set_sidebar_collapsed', { collapsed }),
  getLibraryArtists: () => invoke<LibraryArtist[]>('get_library_artists'),
  getHomeRecs: () => invoke<HomeRecs>('get_home_recs'),
  getSearch: () => invoke<SearchView>('get_search'),
  submitSearch: (query, filter) => invoke('submit_search', { query, filter }),
  setSearchFilter: (filter) => invoke('set_search_filter', { filter }),
  setSearchKind: (kind) => invoke('set_search_kind', { kind }),
  getHitPage: (id, retry) => invoke<HitPage>('get_hit_page', { id, retry }),
  onSearchChanged: (handler) =>
    listen<SearchView>(SEARCH_CHANGED, (event) => handler(event.payload)),
  onNavigationChanged: (handler) =>
    listen<NavigationState>(NAVIGATION_CHANGED, (event) => handler(event.payload)),
  getMiniPlayer: () => invoke<boolean>('get_mini_player'),
  setMiniPlayer: (on) => invoke<boolean>('set_mini_player', { on }),
  dragMiniPlayer: () => invoke('drag_mini_player'),
  onMiniPlayerChanged: (handler) =>
    listen<boolean>(MINI_PLAYER_CHANGED, (event) => handler(event.payload)),
  ...playerBridge,
  ...libraryBridge,
};
