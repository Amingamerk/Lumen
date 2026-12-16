// Fake Bridge implementation for testing
import type {
  AccountStatus,
  AvailableUpdate,
  AboutInfo,
  AppSnapshot,
  Bridge,
  Candidate,
  DisconnectFailure,
  HistoryChanged,
  LibrarySummary,
  LikesChanged,
  Matching,
  NavigationState,
  LibraryArtist,
  PanelWidths,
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
  YoutubeImport,
  SpotifyImport,
  SourceKind,
  SpotifyPlayback,
  TrackRow,
  TrackSlice,
} from '../ipc';
import {
  idleState,
  queueSlice,
  snapshot,
  spotifyImport,
  soundcloudImport,
  youtubeImport,
  spotifyPlayback,
  matching,
  serviceStatus,
  soundcloudStatus,
  tracks,
  trackSlice,
} from './fixtures';
import { searchView } from './search';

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
  const backupFailedHandlers = new Set<(reason: string) => void>();
  const updateHandlers = new Set<(update: AvailableUpdate) => void>();
  let revision = 0;
  let current: Route = { view: 'home' };
  // The route history, as Rust keeps it: the nearest place is last.
  const behind: Route[] = [];
  const ahead: Route[] = [];

  /** Announces `current` the way Rust does. */
  function show() {
    bridge.emit({
      route: current,
      queueOpen: false,
      canGoBack: behind.length > 0,
      canGoForward: ahead.length > 0,
      revision: ++revision,
    });
  }

  function goTo(route: Route) {
    if (JSON.stringify(route) !== JSON.stringify(current)) {
      behind.push(current);
      ahead.length = 0;
      current = route;
    }
  }

  function step(from: Route[], to: Route[]) {
    const next = from.pop();
    if (!next) return;
    to.push(current);
    current = next;
    show();
  }
  let searchRevision = 0;
  const searchHandlers = new Set<(view: SearchView) => void>();
  const accountHandlers = new Set<(status: AccountStatus) => void>();
  const signInFailureHandlers = new Set<(reason: string) => void>();
  const youtubeHandlers = new Set<(status: ServiceStatus) => void>();
  const miniPlayerHandlers = new Set<(on: boolean) => void>();
  const soundcloudHandlers = new Set<(status: SoundcloudStatus) => void>();
  const spotifyPlaybackHandlers = new Set<(status: SpotifyPlayback) => void>();
  const webPlaybackHandlers = new Set<(enabled: boolean) => void>();
  const likesHandlers = new Set<(change: LikesChanged) => void>();
  const historyHandlers = new Set<(change: HistoryChanged) => void>();
  const playlistHandlers = new Set<(change: PlaylistsChanged) => void>();
  let libraryRevision = 0;
  const spotifyHandlers = new Set<(status: SpotifyImport) => void>();
  const soundcloudImportHandlers = new Set<(status: SoundcloudImport) => void>();
  const youtubeImportHandlers = new Set<(status: YoutubeImport) => void>();
  const matchingHandlers = new Set<(status: Matching) => void>();

  function summaryOf(list: List): PlaylistSummary {
    const durationMs = list.entries.reduce((sum, row) => sum + row.durationMs, 0);
    const coverTrack = list.entries.find((row) => row.hasArt)?.id ?? null;
    return {
      id: list.id,
      name: list.name,
      trackCount: list.entries.length,
      durationMs,
      withoutLength: list.entries.filter((row) => row.durationMs === 0).length,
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
    playHitPage: (id: string, position: number, trackId: string, source?: SourceKind, album?: string) =>
      command(
        'playHitPage',
        id,
        position,
        trackId,
        ...(album !== undefined ? [source, album] : source ? [source] : []),
      ),
    playSearchResult: (trackId: string, source?: SourceKind) =>
      command('playSearchResult', trackId, ...(source ? [source] : [])),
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
    disconnectAllResult: [] as DisconnectFailure[],
    async disconnectAllServices(): Promise<DisconnectFailure[]> {
      await command('disconnectAllServices');
      return bridge.disconnectAllResult;
    },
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
    /** The file name `backUpLibrary` answers with. */
    backupFile: 'library-20261204T101500Z.db',
    /** What `takeBackupProblem` answers, once. */
    backupProblem: null as string | null,
    async backUpLibrary(): Promise<string> {
      await command('backUpLibrary');
      return bridge.backupFile;
    },
    openBackupsFolder: () => command('openBackupsFolder'),
    async takeBackupProblem(): Promise<string | null> {
      bridge.calls.push('takeBackupProblem');
      const problem = bridge.backupProblem;
      bridge.backupProblem = null;
      return problem;
    },
    async onBackupFailed(handler: (reason: string) => void) {
      bridge.calls.push('onBackupFailed');
      backupFailedHandlers.add(handler);
      return () => {
        backupFailedHandlers.delete(handler);
      };
    },
    emitBackupFailed(reason: string) {
      for (const handler of backupFailedHandlers) handler(reason);
    },
    /** What `getAvailableUpdate` answers. */
    availableUpdate: null as AvailableUpdate | null,
    async getAvailableUpdate(): Promise<AvailableUpdate | null> {
      bridge.calls.push('getAvailableUpdate');
      return bridge.availableUpdate;
    },
    async onUpdateAvailable(handler: (update: AvailableUpdate) => void) {
      bridge.calls.push('onUpdateAvailable');
      updateHandlers.add(handler);
      return () => {
        updateHandlers.delete(handler);
      };
    },
    emitUpdateAvailable(update: AvailableUpdate) {
      for (const handler of updateHandlers) handler(update);
    },
    openReleasePage: () => command('openReleasePage'),
    /** What `getYtdlpAutoUpdate` answers. */
    ytdlpAutoUpdate: true,
    aboutInfo: {
      lumenVersion: '1.0.0',
      ytdlpVersion: '2026.11.23',
      ytdlpSource: 'bundled',
      ytdlpUpdateRejected: false,
      denoVersion: 'v2.9.8',
      licensesAvailable: true,
    } as AboutInfo,
    async getAboutInfo(): Promise<AboutInfo> {
      bridge.calls.push('getAboutInfo');
      return bridge.aboutInfo;
    },
    /** What `getDiagnostics` answers. */
    diagnostics: 'Lumen diagnostics',
    async getDiagnostics(): Promise<string> {
      await command('getDiagnostics');
      return bridge.diagnostics;
    },
    openLicensesFolder: () => command('openLicensesFolder'),
    async getYtdlpAutoUpdate(): Promise<boolean> {
      bridge.calls.push('getYtdlpAutoUpdate');
      return bridge.ytdlpAutoUpdate;
    },
    async setYtdlpAutoUpdate(enabled: boolean): Promise<boolean> {
      await command('setYtdlpAutoUpdate', enabled);
      bridge.ytdlpAutoUpdate = enabled;
      return enabled;
    },
    openLogsFolder: () => command('openLogsFolder'),
    /** What `getCloseToTray` answers. */
    closeToTray: true,
    async getCloseToTray(): Promise<boolean> {
      bridge.calls.push('getCloseToTray');
      return bridge.closeToTray;
    },
    async setCloseToTray(enabled: boolean): Promise<boolean> {
      await command('setCloseToTray', enabled);
      bridge.closeToTray = enabled;
      return enabled;
    },
    /** What `getMiniPlayer` answers; `setMiniPlayer` changes it and tells the listeners. */
    miniPlayer: false,
    get miniPlayerListeners() {
      return miniPlayerHandlers.size;
    },
    emitMiniPlayer(on: boolean) {
      bridge.miniPlayer = on;
      for (const handler of miniPlayerHandlers) handler(on);
    },
    async getMiniPlayer(): Promise<boolean> {
      bridge.calls.push('getMiniPlayer');
      return bridge.miniPlayer;
    },
    async setMiniPlayer(on: boolean): Promise<boolean> {
      await command('setMiniPlayer', on);
      if (bridge.miniPlayer !== on) bridge.emitMiniPlayer(on);
      return on;
    },
    dragMiniPlayer: () => command('dragMiniPlayer'),
    async onMiniPlayerChanged(handler: (on: boolean) => void) {
      bridge.calls.push('onMiniPlayerChanged');
      miniPlayerHandlers.add(handler);
      return () => {
        miniPlayerHandlers.delete(handler);
      };
    },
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
    /** What `getSpotifyWebPlayback` answers. */
    spotifyWebPlayback: true,
    async getSpotifyWebPlayback(): Promise<boolean> {
      bridge.calls.push('getSpotifyWebPlayback');
      return bridge.spotifyWebPlayback;
    },
    async setSpotifyWebPlayback(enabled: boolean): Promise<boolean> {
      await command('setSpotifyWebPlayback', enabled);
      bridge.spotifyWebPlayback = enabled;
      for (const handler of webPlaybackHandlers) handler(enabled);
      return enabled;
    },
    async onSpotifyWebPlaybackChanged(handler: (enabled: boolean) => void) {
      bridge.calls.push('onSpotifyWebPlaybackChanged');
      webPlaybackHandlers.add(handler);
      return () => {
        webPlaybackHandlers.delete(handler);
      };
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
      goTo(route);
      if (announce) show();
    },
    async goBack() {
      await command('goBack');
      step(behind, ahead);
    },
    async goForward() {
      await command('goForward');
      step(ahead, behind);
    },
    /** What `getPanelWidths` answers, and what `setPanelWidths` keeps. */
    panelWidths: { left: 264, right: 320 } as PanelWidths,
    savedPanelWidths: [] as PanelWidths[],
    failPanelWidths: null as string | null,
    async getPanelWidths(): Promise<PanelWidths> {
      bridge.calls.push('getPanelWidths');
      if (bridge.failPanelWidths) throw bridge.failPanelWidths;
      return bridge.panelWidths;
    },
    async setPanelWidths(widths: PanelWidths): Promise<PanelWidths> {
      bridge.savedPanelWidths.push(widths);
      if (bridge.failPanelWidths) throw bridge.failPanelWidths;
      bridge.panelWidths = widths;
      return widths;
    },
    /** The source of every `getHome`, in order. */
    homeSources: [] as (SourceKind | null)[],
    /** The playlists played, the latest first. */
    playedLists: [] as string[],
    sidebarCollapsed: false,
    async getSidebarCollapsed(): Promise<boolean> {
      bridge.calls.push('getSidebarCollapsed');
      return bridge.sidebarCollapsed;
    },
    async setSidebarCollapsed(collapsed: boolean): Promise<boolean> {
      bridge.calls.push('setSidebarCollapsed');
      bridge.sidebarCollapsed = collapsed;
      return collapsed;
    },
    libraryArtists: [] as LibraryArtist[],
    async getLibraryArtists(): Promise<LibraryArtist[]> {
      bridge.calls.push('getLibraryArtists');
      return bridge.libraryArtists;
    },
    /** Like Rust: a few of each, from the same lists the library views read. */
    async getHome(source: SourceKind | null): Promise<HomeView> {
      catalogCall('getHome');
      bridge.homeSources.push(source);
      const has = (row: TrackRow) => !source || row.sources.some((tag) => tag.source === source);
      const listHas = (list: PlaylistSummary) =>
        !source ||
        (list.importedFrom
          ? list.importedFrom === source
          : listOf(list.id).entries.some(has));
      const recent = bridge.played.filter(has).slice(0, 8);
      const liked = bridge.likedIds
        .map((id) => bridge.rowsById.get(id) ?? { ...tracks()[0], id })
        .filter(has);
      const lists = summaries().filter(listHas);
      const played = bridge.playedLists.flatMap((id) => lists.find((list) => list.id === id) ?? []);
      const first = played.slice(0, Math.max(4, 8 - recent.length));
      return {
        source,
        quick: [
          ...first.map((playlist) => ({ kind: 'playlist' as const, playlist })),
          ...recent.slice(0, 8 - first.length).map((track) => ({ kind: 'song' as const, track })),
        ],
        recent,
        liked: liked.slice(0, 24),
        playlists: lists.slice(0, 8),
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
        show();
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
    updateFromSoundcloud: () => command('updateFromSoundcloud'),
    cancelSoundcloudImport: () => command('cancelSoundcloudImport'),
    async onSoundcloudImportChanged(handler: (status: SoundcloudImport) => void) {
      bridge.calls.push('onSoundcloudImportChanged');
      soundcloudImportHandlers.add(handler);
      return () => {
        soundcloudImportHandlers.delete(handler);
      };
    },
    /** What `getYoutubeImport` answers. */
    youtubeImported: youtubeImport(),
    /** The rows `getYoutubeSlice` answers from. */
    youtubeSongs: [] as TrackRow[],
    failYoutubeImport: null as string | null,
    emitYoutubeImport(status: YoutubeImport) {
      for (const handler of youtubeImportHandlers) handler(status);
    },
    async getYoutubeImport(): Promise<YoutubeImport> {
      bridge.calls.push('getYoutubeImport');
      if (bridge.failYoutubeImport) throw bridge.failYoutubeImport;
      return bridge.youtubeImported;
    },
    async getYoutubeSlice(offset: number, limit: number): Promise<TrackSlice> {
      bridge.calls.push('getYoutubeSlice');
      const rows = bridge.youtubeSongs;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    importFromYoutube: () => command('importFromYoutube'),
    updateFromYoutube: () => command('updateFromYoutube'),
    cancelYoutubeImport: () => command('cancelYoutubeImport'),
    async onYoutubeImportChanged(handler: (status: YoutubeImport) => void) {
      bridge.calls.push('onYoutubeImportChanged');
      youtubeImportHandlers.add(handler);
      return () => {
        youtubeImportHandlers.delete(handler);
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
    updateFromSpotify: () => command('updateFromSpotify'),
    cancelSpotifyImport: () => command('cancelSpotifyImport'),
    async onSpotifyImportChanged(handler: (status: SpotifyImport) => void) {
      bridge.calls.push('onSpotifyImportChanged');
      spotifyHandlers.add(handler);
      return () => {
        spotifyHandlers.delete(handler);
      };
    },
    /** The colours Rust has taken from covers, by track id. Others have none yet. */
    artworkColors: {} as Record<string, string>,
    artworkColorAsks: [] as string[],
    async getArtworkColor(trackId: string): Promise<string | null> {
      bridge.artworkColorAsks.push(trackId);
      return bridge.artworkColors[trackId] ?? null;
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
