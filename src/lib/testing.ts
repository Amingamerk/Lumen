// Test double for the Rust side. Only imported by tests.
import type {
  AccountStatus,
  AppSnapshot,
  Bridge,
  Candidate,
  HistoryChanged,
  LibrarySummary,
  LikesChanged,
  Matching,
  NavigationState,
  PlayerPosition,
  PlayerState,
  PlayList,
  PlaylistsChanged,
  PlaylistSummary,
  QueueSlice,
  ReviewRow,
  ReviewSlice,
  Route,
  SearchKind,
  HitPage,
  SearchView,
  ServiceStatus,
  SoundcloudStatus,
  HomeRecs,
  HomeView,
  SourceFilter,
  SoundcloudImport,
  SpotifyImport,
  SourceKind,
  SpotifyPlayback,
  TrackRow,
  TrackSlice,
} from './ipc';
import { AccountStore } from './stores/account.svelte';
import { AppStore } from './stores/app.svelte';
import { CatalogStore } from './stores/catalog.svelte';
import { LibraryStore } from './stores/library.svelte';
import { PlayerStore } from './stores/player.svelte';
import { PlaylistsStore } from './stores/playlists.svelte';
import { QueueStore } from './stores/queue.svelte';
import { SoundcloudStore } from './stores/soundcloud.svelte';
import { SoundcloudImportStore } from './stores/soundcloudImport.svelte';
import { SpotifyStore } from './stores/spotify.svelte';
import { SpotifyPlaybackStore } from './stores/spotifyPlayback.svelte';
import { YoutubeStore } from './stores/youtube.svelte';

/** Every store the app takes, mirroring the same fake. */
export function appStores(bridge: Bridge) {
  return {
    store: new AppStore(bridge),
    catalog: new CatalogStore(bridge),
    library: new LibraryStore(bridge),
    player: new PlayerStore(bridge),
    playlists: new PlaylistsStore(bridge),
    queue: new QueueStore(bridge),
    account: new AccountStore(bridge),
    youtube: new YoutubeStore(bridge),
    soundcloud: new SoundcloudStore(bridge),
    spotify: new SpotifyStore(bridge),
    spotifyAccount: new SpotifyPlaybackStore(bridge),
    soundcloudImport: new SoundcloudImportStore(bridge),
  };
}

export function soundcloudImport(
  change: Partial<SoundcloudImport> & Pick<SoundcloudImport, 'state'> = { state: 'idle' },
): SoundcloudImport {
  return { revision: 0, imported: 0, read: 0, playlists: null, ...change } as SoundcloudImport;
}

export function spotifyImport(
  change: Partial<SpotifyImport> & Pick<SpotifyImport, 'state'> = { state: 'idle' },
): SpotifyImport {
  return {
    revision: 0,
    imported: 0,
    read: 0,
    total: null,
    playlists: null,
    signInKept: false,
    ...change,
  } as SpotifyImport;
}

export function spotifyPlayback(overrides: Partial<SpotifyPlayback> = {}): SpotifyPlayback {
  return { revision: 0, connected: false, problem: null, paused: null, ...overrides };
}

export function matching(
  change: Partial<Matching> & Pick<Matching, 'state'> = { state: 'idle' },
): Matching {
  return { revision: 0, matched: 0, total: 0, ...change } as Matching;
}

export function serviceStatus(overrides: Partial<ServiceStatus> = {}): ServiceStatus {
  return { revision: 1, gate: { state: 'ready' }, check: 'unchecked', ...overrides };
}

export function soundcloudStatus(overrides: Partial<SoundcloudStatus> = {}): SoundcloudStatus {
  return {
    revision: 1,
    account: 'disconnected',
    name: null,
    checking: false,
    problem: null,
    gate: { state: 'ready' },
    ...overrides,
  };
}

export function playerState(overrides: Partial<PlayerState> = {}): PlayerState {
  return {
    revision: 1,
    status: 'playing',
    current: { key: 1, track: tracks()[0], autoplay: false, alone: false },
    positionMs: 0,
    durationMs: 201_000,
    volume: 80,
    canNext: true,
    canPrevious: true,
    upcoming: 3,
    history: 0,
    queueRevision: 1,
    shuffle: false,
    repeat: 'off',
    error: null,
    skipped: null,
    service: null,
    ...overrides,
  };
}

export function idleState(): PlayerState {
  return playerState({
    revision: 0,
    status: 'idle',
    current: null,
    durationMs: 0,
    canNext: false,
    canPrevious: false,
    upcoming: 0,
    history: 0,
    queueRevision: 0,
  });
}

/** Upcoming entries numbered from 1; entry `n` has the key `n + 9`. */
export function queueSlice(
  offset: number,
  limit: number,
  total: number,
  queueRevision = 1,
): QueueSlice {
  const { tracks: rows } = trackSlice(offset, limit, total);
  return {
    queueRevision,
    offset,
    total,
    items: rows.map((track, at) => ({ key: offset + at + 10, track, autoplay: false })),
  };
}

export function snapshot(): AppSnapshot {
  return {
    navigation: { route: { view: 'home' }, queueOpen: false, revision: 0 },
  };
}

export function tracks(): TrackRow[] {
  return [
    {
      id: 't1',
      title: 'Harbor Lights',
      artists: ['Mira Sol', 'Juno Park'],
      album: 'Low Tide',
      durationMs: 201_000,
      hasArt: true,
      sources: [{ source: 'youtube', badge: 'YT' }],
    },
    {
      id: 't2',
      title: 'Lamplighter',
      artists: ['Juno Park'],
      album: null,
      durationMs: 189_000,
      hasArt: false,
      sources: [
        { source: 'spotify', badge: 'SP' },
        { source: 'youtube', badge: 'YT' },
      ],
    },
  ];
}

/** The rows Rust would send for this window of a list of `total` numbered Tracks. */
export function trackSlice(offset: number, limit: number, total: number): TrackSlice {
  const length = Math.max(0, Math.min(limit, total - offset));
  return {
    total,
    offset,
    tracks: Array.from({ length }, (_, at) => ({
      ...tracks()[0],
      id: `n${offset + at + 1}`,
      title: `Track ${offset + at + 1}`,
    })),
  };
}

/** The same results whatever is asked: matching is Rust's job, and tested there. */
export function searchView(
  query: string,
  filter: SourceFilter,
  overrides: Partial<SearchView> = {},
): SearchView {
  return {
    revision: 0,
    query,
    filter,
    kind: 'all',
    status: 'results',
    youtube: overrides.status ?? 'results',
    soundcloud: 'idle',
    spotify: 'idle',
    top: null,
    tracks: tracks(),
    albums: [],
    artists: [],
    playlists: [],
    ...overrides,
  };
}

/** A promise the test settles when it chooses, to put answers out of order. */
export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

type Answer = (
  query: string,
  filter: SourceFilter,
  kind: SearchKind,
) => SearchView | Promise<SearchView>;

/** A local playlist the fake keeps. */
interface List {
  id: string;
  name: string;
  entries: TrackRow[];
  importedFrom?: PlaylistSummary['importedFrom'];
}

/** Records what the UI asks for and, unless told not to, answers like Rust does. */
export function fakeBridge({ announce = true } = {}) {
  const handlers = new Set<(navigation: NavigationState) => void>();
  const playerHandlers = new Set<(state: PlayerState) => void>();
  const positionHandlers = new Set<(position: PlayerPosition) => void>();
  const adSkippedHandlers = new Set<() => void>();
  let revision = 0;
  let current: Route = { view: 'home' };
  let searchRevision = 0;
  const searchHandlers = new Set<(view: SearchView) => void>();
  const accountHandlers = new Set<(status: AccountStatus) => void>();
  const signInFailureHandlers = new Set<(reason: string) => void>();
  const youtubeHandlers = new Set<(status: ServiceStatus) => void>();
  const soundcloudHandlers = new Set<(status: SoundcloudStatus) => void>();
  const spotifyPlaybackHandlers = new Set<(status: SpotifyPlayback) => void>();
  const likesHandlers = new Set<(change: LikesChanged) => void>();
  const historyHandlers = new Set<(change: HistoryChanged) => void>();
  const playlistHandlers = new Set<(change: PlaylistsChanged) => void>();
  let libraryRevision = 0;
  const spotifyHandlers = new Set<(status: SpotifyImport) => void>();
  const soundcloudImportHandlers = new Set<(status: SoundcloudImport) => void>();
  const matchingHandlers = new Set<(status: Matching) => void>();

  function summaryOf(list: List): PlaylistSummary {
    const durationMs = list.entries.reduce((sum, row) => sum + row.durationMs, 0);
    const coverTrack = list.entries.find((row) => row.hasArt)?.id ?? null;
    return {
      id: list.id,
      name: list.name,
      trackCount: list.entries.length,
      durationMs,
      coverTrack,
      importedFrom: list.importedFrom ?? null,
    };
  }

  const summaries = (): PlaylistSummary[] => bridge.lists.map(summaryOf);

  function listOf(id: string): List {
    const found = bridge.lists.find((list) => list.id === id);
    // Rust rejects with a plain string.
    if (!found) throw `there is no playlist with the id “${id}”`;
    return found;
  }

  /** Like Rust: every change is answered with an event carrying the whole list. */
  function announcePlaylists(changed: string) {
    bridge.emitPlaylists({ revision: ++libraryRevision, playlists: summaries(), changed });
  }

  function catalogCall(name: string) {
    bridge.calls.push(name);
    if (bridge.failCatalog) throw bridge.failCatalog;
  }

  /** Answers a search the way Rust does: with an event. */
  async function announceSearch() {
    const revision = ++searchRevision;
    const { query, filter, kind } = bridge.remembered;
    const view = await bridge.answer(query, filter, kind);
    bridge.emitSearch({ ...view, revision });
  }

  /** Records a player command. Like Rust, it answers only through events. */
  async function command(name: string, ...args: unknown[]): Promise<void> {
    bridge.commands.push([name, ...args]);
    if (bridge.failCommands) throw bridge.failCommands;
    await bridge.beforeReply?.(name);
  }

  const bridge = {
    calls: [] as string[],
    commands: [] as unknown[][],
    failCommands: null as string | null,
    beforeReply: null as ((name: string) => Promise<void> | undefined) | null,
    /** What `getPlayerState` answers. */
    snapshotState: idleState(),
    queueRequests: [] as { offset: number; limit: number }[],
    /** What `getQueue` answers. */
    answerQueue: ((offset: number, limit: number) => queueSlice(offset, limit, 3)) as (
      offset: number,
      limit: number,
    ) => QueueSlice | Promise<QueueSlice>,
    historyRequests: [] as { offset: number; limit: number }[],
    /** What `getQueueHistory` answers. */
    answerHistory: ((offset: number, limit: number) => queueSlice(offset, limit, 0)) as (
      offset: number,
      limit: number,
    ) => QueueSlice | Promise<QueueSlice>,
    get playerListeners() {
      return playerHandlers.size + positionHandlers.size + adSkippedHandlers.size;
    },
    emitPlayer(state: PlayerState) {
      for (const handler of playerHandlers) handler(state);
    },
    emitPosition(position: PlayerPosition) {
      for (const handler of positionHandlers) handler(position);
    },
    async onPlayerChanged(handler: (state: PlayerState) => void) {
      bridge.calls.push('onPlayerChanged');
      playerHandlers.add(handler);
      return () => {
        playerHandlers.delete(handler);
      };
    },
    async onPlayerPosition(handler: (position: PlayerPosition) => void) {
      bridge.calls.push('onPlayerPosition');
      positionHandlers.add(handler);
      return () => {
        positionHandlers.delete(handler);
      };
    },
    emitSpotifyAdSkipped() {
      for (const handler of adSkippedHandlers) handler();
    },
    async onSpotifyAdSkipped(handler: () => void) {
      bridge.calls.push('onSpotifyAdSkipped');
      adSkippedHandlers.add(handler);
      return () => {
        adSkippedHandlers.delete(handler);
      };
    },
    async getPlayerState(): Promise<PlayerState> {
      bridge.calls.push('getPlayerState');
      return bridge.snapshotState;
    },
    async getQueue(offset: number, limit: number): Promise<QueueSlice> {
      bridge.queueRequests.push({ offset, limit });
      return bridge.answerQueue(offset, limit);
    },
    async getQueueHistory(offset: number, limit: number): Promise<QueueSlice> {
      bridge.historyRequests.push({ offset, limit });
      return bridge.answerHistory(offset, limit);
    },
    playSearchResult: (trackId: string) => command('playSearchResult', trackId),
    togglePlay: () => command('togglePlay'),
    switchSource: (source: SourceKind) => command('switchSource', source),
    nextTrack: () => command('nextTrack'),
    previousTrack: () => command('previousTrack'),
    seek: (positionMs: number) => command('seek', positionMs),
    seekBy: (deltaMs: number) => command('seekBy', deltaMs),
    setVolume: (volume: number) => command('setVolume', volume),
    changeVolume: (delta: number) => command('changeVolume', delta),
    toggleShuffle: () => command('toggleShuffle'),
    cycleRepeat: () => command('cycleRepeat'),
    moveQueueEntry: (key: number, before: number | null) => command('moveQueueEntry', key, before),
    queueTrack: (trackId: string, placement: string) => command('queueTrack', trackId, placement),
    /** What `startRadio` says. */
    radioNotice: null as string | null,
    async startRadio(trackId: string): Promise<string | null> {
      await command('startRadio', trackId);
      return bridge.radioNotice;
    },
    jumpToQueueEntry: (key: number) => command('jumpToQueueEntry', key),
    removeQueueEntry: (key: number) => command('removeQueueEntry', key),
    clearQueue: () => command('clearQueue'),
    toggleQueue: () => command('toggleQueue'),
    /** The ids of the liked songs, newest like first. */
    likedIds: [] as string[],
    /** The rows `getLikedSlice` and `getRecentSlice` answer from. */
    played: [] as TrackRow[],
    rowsById: new Map<string, TrackRow>(),
    problem: null as string | null,
    likedAsked: [] as string[][],
    get libraryListeners() {
      return likesHandlers.size + historyHandlers.size;
    },
    emitLikes(change: LikesChanged) {
      for (const handler of likesHandlers) handler(change);
    },
    emitHistory(change: HistoryChanged) {
      for (const handler of historyHandlers) handler(change);
    },
    async getLibrarySummary(): Promise<LibrarySummary> {
      bridge.calls.push('getLibrarySummary');
      return {
        revision: libraryRevision,
        likedCount: bridge.likedIds.length,
        playedCount: bridge.played.length,
        problem: bridge.problem,
      };
    },
    /** Like Rust: the change is answered with an event, once. */
    async likeTrack(trackId: string) {
      await command('likeTrack', trackId);
      if (bridge.likedIds.includes(trackId)) return;
      bridge.likedIds = [trackId, ...bridge.likedIds];
      bridge.emitLikes({
        revision: ++libraryRevision,
        trackId,
        liked: true,
        likedCount: bridge.likedIds.length,
      });
    },
    async unlikeTrack(trackId: string) {
      await command('unlikeTrack', trackId);
      if (!bridge.likedIds.includes(trackId)) return;
      bridge.likedIds = bridge.likedIds.filter((id) => id !== trackId);
      bridge.emitLikes({
        revision: ++libraryRevision,
        trackId,
        liked: false,
        likedCount: bridge.likedIds.length,
      });
    },
    async getLikedIds(trackIds: string[]): Promise<string[]> {
      bridge.likedAsked.push(trackIds);
      return trackIds.filter((id) => bridge.likedIds.includes(id));
    },
    async getLikedSlice(offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getLikedSlice');
      const rows = bridge.likedIds.map((id) => bridge.rowsById.get(id) ?? { ...tracks()[0], id });
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    async getRecentSlice(offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getRecentSlice');
      const rows = bridge.played;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    playList: (list: PlayList, position: number, trackId: string, source?: SourceKind) =>
      command('playList', list, position, trackId, ...(source ? [source] : [])),
    async onLikesChanged(handler: (change: LikesChanged) => void) {
      bridge.calls.push('onLikesChanged');
      likesHandlers.add(handler);
      return () => {
        likesHandlers.delete(handler);
      };
    },
    async onHistoryChanged(handler: (change: HistoryChanged) => void) {
      bridge.calls.push('onHistoryChanged');
      historyHandlers.add(handler);
      return () => {
        historyHandlers.delete(handler);
      };
    },
    /** What `getAccountStatus` answers. */
    accountStatus: 'disconnected' as AccountStatus,
    beforeAccountStatus: null as (() => Promise<unknown>) | null,
    get accountListeners() {
      return accountHandlers.size + signInFailureHandlers.size;
    },
    emitAccount(status: AccountStatus) {
      for (const handler of accountHandlers) handler(status);
    },
    emitSignInFailed(reason: string) {
      for (const handler of signInFailureHandlers) handler(reason);
    },
    async getAccountStatus(): Promise<AccountStatus> {
      bridge.calls.push('getAccountStatus');
      // Read before waiting, as an answer already on its way would be.
      const status = bridge.accountStatus;
      await bridge.beforeAccountStatus?.();
      return status;
    },
    signIn: () => command('signIn'),
    disconnect: () => command('disconnect'),
    async onAccountChanged(handler: (status: AccountStatus) => void) {
      bridge.calls.push('onAccountChanged');
      accountHandlers.add(handler);
      return () => {
        accountHandlers.delete(handler);
      };
    },
    async onSignInFailed(handler: (reason: string) => void) {
      bridge.calls.push('onSignInFailed');
      signInFailureHandlers.add(handler);
      return () => {
        signInFailureHandlers.delete(handler);
      };
    },
    /** What `getYoutubeStatus` answers. */
    youtubeStatus: serviceStatus({ revision: 0 }),
    beforeYoutubeStatus: null as (() => Promise<unknown>) | null,
    get youtubeListeners() {
      return youtubeHandlers.size;
    },
    emitYoutube(status: ServiceStatus) {
      for (const handler of youtubeHandlers) handler(status);
    },
    async getYoutubeStatus(): Promise<ServiceStatus> {
      bridge.calls.push('getYoutubeStatus');
      const status = bridge.youtubeStatus;
      await bridge.beforeYoutubeStatus?.();
      return status;
    },
    resumeYoutube: () => command('resumeYoutube'),
    async onYoutubeStatusChanged(handler: (status: ServiceStatus) => void) {
      bridge.calls.push('onYoutubeStatusChanged');
      youtubeHandlers.add(handler);
      return () => {
        youtubeHandlers.delete(handler);
      };
    },
    /** What `getSpotifyPlayback` answers. */
    spotifyPlayback: spotifyPlayback(),
    get spotifyPlaybackListeners() {
      return spotifyPlaybackHandlers.size;
    },
    emitSpotifyPlayback(status: SpotifyPlayback) {
      for (const handler of spotifyPlaybackHandlers) handler(status);
    },
    async getSpotifyPlayback(): Promise<SpotifyPlayback> {
      bridge.calls.push('getSpotifyPlayback');
      return bridge.spotifyPlayback;
    },
    connectSpotifyPlayback: () => command('connectSpotifyPlayback'),
    disconnectSpotifyPlayback: () => command('disconnectSpotifyPlayback'),
    async onSpotifyPlaybackChanged(handler: (status: SpotifyPlayback) => void) {
      bridge.calls.push('onSpotifyPlaybackChanged');
      spotifyPlaybackHandlers.add(handler);
      return () => {
        spotifyPlaybackHandlers.delete(handler);
      };
    },
    /** What `getSoundcloudStatus` answers. */
    soundcloud: soundcloudStatus({ revision: 0 }),
    get soundcloudListeners() {
      return soundcloudHandlers.size;
    },
    emitSoundcloud(status: SoundcloudStatus) {
      for (const handler of soundcloudHandlers) handler(status);
    },
    async getSoundcloudStatus(): Promise<SoundcloudStatus> {
      bridge.calls.push('getSoundcloudStatus');
      return bridge.soundcloud;
    },
    connectSoundcloud: () => command('connectSoundcloud'),
    disconnectSoundcloud: () => command('disconnectSoundcloud'),
    checkSoundcloud: () => command('checkSoundcloud'),
    resumeSoundcloud: () => command('resumeSoundcloud'),
    async onSoundcloudChanged(handler: (status: SoundcloudStatus) => void) {
      bridge.calls.push('onSoundcloudChanged');
      soundcloudHandlers.add(handler);
      return () => {
        soundcloudHandlers.delete(handler);
      };
    },
    requested: [] as Route[],
    /** What was submitted with Enter or "Try again". */
    searches: [] as { query: string; filter: SourceFilter }[],
    filterChanges: [] as SourceFilter[],
    kindChanges: [] as SearchKind[],
    remembered: { query: '', filter: 'all' as SourceFilter, kind: 'all' as SearchKind },
    answer: ((query, filter, kind) => searchView(query, filter, { kind })) as Answer,
    failNavigate: null as string | null,
    failSnapshot: null as Error | null,
    failCatalog: null as string | null,
    beforeSnapshot: null as (() => void) | null,
    beforeRemembered: null as (() => Promise<void>) | null,
    beforeSlice: null as (() => Promise<void>) | null,
    slices: [] as { id: string; offset: number; limit: number }[],
    failSlices: null as string | null,
    /** The local playlists, in the order they were made, with their entries. */
    lists: [{ id: 'night-shift', name: 'Night shift', entries: trackSlice(0, 2, 2).tracks }] as List[],
    get listeners() {
      return handlers.size;
    },
    emit(navigation: NavigationState) {
      for (const handler of handlers) handler(navigation);
    },
    async getAppState(): Promise<AppSnapshot> {
      bridge.calls.push('getAppState');
      if (bridge.failSnapshot) throw bridge.failSnapshot;
      bridge.beforeSnapshot?.();
      return snapshot();
    },
    async navigate(route: Route) {
      bridge.requested.push(route);
      // Rust rejects with a plain string.
      if (bridge.failNavigate) throw bridge.failNavigate;
      if (route.view === 'playlist' && !bridge.lists.some((list) => list.id === route.id)) {
        throw `there is no playlist with the id “${route.id}”`;
      }
      current = route;
      if (announce) bridge.emit({ route, queueOpen: false, revision: ++revision });
    },
    /** Like Rust: a few of each, from the same lists the library views read. */
    async getHome(): Promise<HomeView> {
      catalogCall('getHome');
      const liked = bridge.likedIds.map((id) => bridge.rowsById.get(id) ?? { ...tracks()[0], id });
      return {
        recent: bridge.played.slice(0, 8),
        liked: liked.slice(0, 8),
        playlists: summaries().slice(0, 8),
      };
    },
    /** What `getHomeRecs` answers. */
    homeRecs: { because: null, more: [], rediscover: [] } as HomeRecs,
    async getHomeRecs(): Promise<HomeRecs> {
      catalogCall('getHomeRecs');
      return bridge.homeRecs;
    },
    async getPlaylists(): Promise<PlaylistsChanged> {
      bridge.calls.push('getPlaylists');
      return { revision: libraryRevision, playlists: summaries(), changed: null };
    },
    async getPlaylistSlice(id: string, offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getPlaylistSlice');
      bridge.slices.push({ id, offset, limit });
      if (bridge.failSlices) throw bridge.failSlices;
      await bridge.beforeSlice?.();
      const rows = listOf(id).entries;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    async createPlaylist(name: string): Promise<PlaylistSummary> {
      await command('createPlaylist', name);
      if (!name.trim()) throw 'a playlist needs a name';
      const list = { id: `p${bridge.lists.length + 1}`, name: name.trim(), entries: [] };
      bridge.lists = [...bridge.lists, list];
      announcePlaylists(list.id);
      return summaryOf(list);
    },
    async renamePlaylist(id: string, name: string) {
      await command('renamePlaylist', id, name);
      listOf(id).name = name.trim();
      announcePlaylists(id);
    },
    async deletePlaylist(id: string) {
      await command('deletePlaylist', id);
      listOf(id);
      bridge.lists = bridge.lists.filter((list) => list.id !== id);
      announcePlaylists(id);
      // Like Rust: a page whose playlist is gone gives way to the Library.
      if (current.view === 'playlist' && current.id === id) {
        current = { view: 'library' };
        bridge.emit({ route: current, queueOpen: false, revision: ++revision });
      }
    },
    async addToPlaylist(id: string, trackId: string) {
      await command('addToPlaylist', id, trackId);
      const row = bridge.rowsById.get(trackId) ?? { ...tracks()[0], id: trackId };
      listOf(id).entries.push(row);
      announcePlaylists(id);
    },
    async removeFromPlaylist(id: string, position: number, trackId: string) {
      await command('removeFromPlaylist', id, position, trackId);
      const list = listOf(id);
      if (list.entries[position]?.id !== trackId) return;
      list.entries.splice(position, 1);
      announcePlaylists(id);
    },
    get playlistListeners() {
      return playlistHandlers.size;
    },
    emitPlaylists(change: PlaylistsChanged) {
      for (const handler of playlistHandlers) handler(change);
    },
    async onPlaylistsChanged(handler: (change: PlaylistsChanged) => void) {
      bridge.calls.push('onPlaylistsChanged');
      playlistHandlers.add(handler);
      return () => {
        playlistHandlers.delete(handler);
      };
    },
    /** What `getMatching` answers. */
    matching: matching(),
    emitMatching(status: Matching) {
      for (const handler of matchingHandlers) handler(status);
    },
    async getMatching(): Promise<Matching> {
      bridge.calls.push('getMatching');
      return bridge.matching;
    },
    resumeMatching: () => command('resumeMatching'),
    async onMatchingChanged(handler: (status: Matching) => void) {
      bridge.calls.push('onMatchingChanged');
      matchingHandlers.add(handler);
      return () => {
        matchingHandlers.delete(handler);
      };
    },
    /** The rows `getReviewSlice` answers from. */
    review: [] as ReviewRow[],
    /** What `searchReplacements` answers. */
    replacements: [] as Candidate[],
    async getReviewSlice(offset: number, limit: number): Promise<ReviewSlice> {
      bridge.calls.push('getReviewSlice');
      const rows = bridge.review;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    playMatch: (trackId: string, video: string) => command('playMatch', trackId, video),
    acceptMatch: (trackId: string, video: string) => command('acceptMatch', trackId, video),
    async searchReplacements(query: string): Promise<Candidate[]> {
      await command('searchReplacements', query);
      return bridge.replacements;
    },
    replaceMatch: (trackId: string, video: string) => command('replaceMatch', trackId, video),
    keepSpotifyMatch: (trackId: string) => command('keepSpotifyMatch', trackId),
    playSpotifyMatch: (trackId: string) => command('playSpotifyMatch', trackId),
    /** What `getSoundcloudImport` answers. */
    soundcloudImported: soundcloudImport(),
    /** The rows `getSoundcloudSlice` answers from. */
    soundcloudSongs: [] as TrackRow[],
    failSoundcloudImport: null as string | null,
    emitSoundcloudImport(status: SoundcloudImport) {
      for (const handler of soundcloudImportHandlers) handler(status);
    },
    async getSoundcloudImport(): Promise<SoundcloudImport> {
      bridge.calls.push('getSoundcloudImport');
      if (bridge.failSoundcloudImport) throw bridge.failSoundcloudImport;
      return bridge.soundcloudImported;
    },
    async getSoundcloudSlice(offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getSoundcloudSlice');
      const rows = bridge.soundcloudSongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromSoundcloud: () => command('importFromSoundcloud'),
    cancelSoundcloudImport: () => command('cancelSoundcloudImport'),
    async onSoundcloudImportChanged(handler: (status: SoundcloudImport) => void) {
      bridge.calls.push('onSoundcloudImportChanged');
      soundcloudImportHandlers.add(handler);
      return () => {
        soundcloudImportHandlers.delete(handler);
      };
    },
    /** What `getSpotifyImport` answers. */
    spotify: spotifyImport(),
    /** The rows `getSpotifySlice` answers from. */
    spotifySongs: [] as TrackRow[],
    failSpotify: null as string | null,
    emitSpotify(status: SpotifyImport) {
      for (const handler of spotifyHandlers) handler(status);
    },
    async getSpotifyImport(): Promise<SpotifyImport> {
      bridge.calls.push('getSpotifyImport');
      if (bridge.failSpotify) throw bridge.failSpotify;
      return bridge.spotify;
    },
    async getSpotifySlice(offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getSpotifySlice');
      const rows = bridge.spotifySongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromSpotify: () => command('importFromSpotify'),
    cancelSpotifyImport: () => command('cancelSpotifyImport'),
    async onSpotifyImportChanged(handler: (status: SpotifyImport) => void) {
      bridge.calls.push('onSpotifyImportChanged');
      spotifyHandlers.add(handler);
      return () => {
        spotifyHandlers.delete(handler);
      };
    },
    /** The pages Rust would list, by hit id. A hit not here has no page. */
    pages: {} as Record<string, HitPage>,
    hitPageAsks: [] as string[],
    /** For each ask, whether the user asked for a retry. */
    hitPageRetries: [] as boolean[],
    failHitPage: null as string | null,
    beforeHitPage: null as (() => Promise<void>) | null,
    async getHitPage(id: string, retry: boolean): Promise<HitPage> {
      catalogCall('getHitPage');
      bridge.hitPageAsks.push(id);
      bridge.hitPageRetries.push(retry);
      await bridge.beforeHitPage?.();
      if (bridge.failHitPage) throw new Error(bridge.failHitPage);
      const page = bridge.pages[id];
      if (!page) throw new Error(`the result ${id} has no page to open`);
      return page;
    },
    async getSearch(): Promise<SearchView> {
      catalogCall('getSearch');
      const { query, filter, kind } = bridge.remembered;
      const asOf = searchRevision;
      await bridge.beforeRemembered?.();
      return { ...(await bridge.answer(query, filter, kind)), revision: asOf };
    },
    async submitSearch(query: string, filter: SourceFilter) {
      catalogCall('submitSearch');
      bridge.searches.push({ query, filter });
      bridge.remembered = { ...bridge.remembered, query, filter };
      await announceSearch();
    },
    async setSearchFilter(filter: SourceFilter) {
      catalogCall('setSearchFilter');
      bridge.filterChanges.push(filter);
      bridge.remembered = { ...bridge.remembered, filter };
      await announceSearch();
    },
    async setSearchKind(kind: SearchKind) {
      catalogCall('setSearchKind');
      bridge.kindChanges.push(kind);
      bridge.remembered = { ...bridge.remembered, kind };
      await announceSearch();
    },
    get searchListeners() {
      return searchHandlers.size;
    },
    emitSearch(view: SearchView) {
      for (const handler of searchHandlers) handler(view);
    },
    async onSearchChanged(handler: (view: SearchView) => void) {
      bridge.calls.push('onSearchChanged');
      searchHandlers.add(handler);
      return () => {
        searchHandlers.delete(handler);
      };
    },
    async onNavigationChanged(handler: (navigation: NavigationState) => void) {
      bridge.calls.push('onNavigationChanged');
      handlers.add(handler);
      return () => {
        handlers.delete(handler);
      };
    },
  } satisfies Bridge & Record<string, unknown>;

  return bridge;
}
