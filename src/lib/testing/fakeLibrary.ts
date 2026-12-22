import type {
  HistoryChanged,
  DiscoverView,
  HomeRecs,
  HomeView,
  FoundSlice,
  IgnoredPlaylist,
  LibraryArtist,
  LibrarySummary,
  LikesChanged,
  ListeningStats,
  PlayList,
  PlaylistsChanged,
  PlaylistSummary,
  PullPlaylistResult,
  SourceKind,
  StatsRange,
  TrackRow,
  TrackSlice,
} from '../ipc';
import type { FakeContext } from './fakeContext';
import { tracks, trackSlice } from './fixtures';

/** A local playlist the fake keeps. */
export interface FakePlaylist {
  id: string;
  name: string;
  entries: TrackRow[];
  importedFrom?: PlaylistSummary['importedFrom'];
  hidden?: boolean;
  /** The id the service knows an imported playlist by. */
  remoteId?: string;
}

export function createFakeLibrary(
  ctx: FakeContext,
  hooks: { onPlaylistDeleted: (id: string) => void },
) {
  const likesHandlers = new Set<(change: LikesChanged) => void>();
  const historyHandlers = new Set<(change: HistoryChanged) => void>();
  const privateSessionHandlers = new Set<(enabled: boolean) => void>();
  const playlistHandlers = new Set<(change: PlaylistsChanged) => void>();
  let libraryRevision = 0;
  let unlikes = 0;
  /** The latest unlike, as Rust holds it: the one that can be undone. */
  let unliked: { removal: number; trackId: string; at: number } | null = null;
  let removals = 0;
  /** The latest removal from a playlist, as Rust holds it: the one that can be undone. */
  let removed: { number: number; id: string; position: number; row: TrackRow } | null = null;

  function summaryOf(list: FakePlaylist): PlaylistSummary {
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

  const summaries = (): PlaylistSummary[] =>
    part.lists.filter((list) => !list.hidden).map(summaryOf);

  function listOf(id: string): FakePlaylist {
    const found = part.lists.find((list) => list.id === id);
    // Rust rejects with a plain string.
    if (!found) throw `there is no playlist with the id “${id}”`;
    return found;
  }

  /** Like Rust: every change is answered with an event carrying the whole list. */
  function announcePlaylists(changed: string) {
    part.emitPlaylists({ revision: ++libraryRevision, playlists: summaries(), changed });
  }

  const part = {
    /** The ids of the liked songs, newest like first. */
    likedIds: [] as string[],
    /** The rows `getLikedSlice` and `getRecentSlice` answer from. */
    played: [] as TrackRow[],
    rowsById: new Map<string, TrackRow>(),
    problem: null as string | null,
    likedAsked: [] as string[][],
    beforeSlice: null as (() => Promise<void>) | null,
    slices: [] as { id: string; offset: number; limit: number }[],
    failSlices: null as string | null,
    /** Every filtered slice asked for, in order. */
    finds: [] as { id: string; text: string; offset: number; limit: number }[],
    beforeFind: null as ((text: string) => Promise<void> | undefined) | null,
    /** The local playlists, in the order they were made, with their entries. */
    lists: [
      { id: 'night-shift', name: 'Night shift', entries: trackSlice(0, 2, 2).tracks },
    ] as FakePlaylist[],
    /** The source of every `getHome`, in order. */
    homeSources: [] as (SourceKind | null)[],
    /** How many songs `pullPlaylistUpdates` says it added. */
    pullAdded: 2,
    /** Whether `pullPlaylistUpdates` says a sign-in has to come first. */
    pullSigningIn: false,
    /** The deleted imported playlists updates skip, the latest first. */
    ignored: [] as IgnoredPlaylist[],
    /** The playlists played, the latest first. */
    playedLists: [] as string[],
    libraryArtists: [] as LibraryArtist[],
    /** What `getHomeRecs` answers. */
    homeRecs: { because: null, more: [], rediscover: [] } as HomeRecs,
    /** What `getDiscover` answers, before its source filter. */
    discover: {
      source: null,
      recentSeeds: [],
      because: [],
      forYou: [],
      playlists: [],
      rediscover: [],
    } as DiscoverView,
    /** The source of every `getDiscover`, in order. */
    discoverSources: [] as (SourceKind | null)[],
    /** The colours Rust has taken from covers, by track id. Others have none yet. */
    artworkColors: {} as Record<string, string>,
    artworkColorAsks: [] as string[],
    /** Session-only private listening mode flag. */
    privateSession: false,
    /** Canned listening stats by range for tests and preview. */
    listeningStatsByRange: {} as Partial<Record<StatsRange, ListeningStats>>,
    get libraryListeners() {
      return likesHandlers.size + historyHandlers.size + privateSessionHandlers.size;
    },
    get playlistListeners() {
      return playlistHandlers.size;
    },
    emitLikes(change: LikesChanged) {
      for (const handler of likesHandlers) handler(change);
    },
    emitHistory(change: HistoryChanged) {
      for (const handler of historyHandlers) handler(change);
    },
    emitPrivateSession(enabled: boolean) {
      part.privateSession = enabled;
      for (const handler of privateSessionHandlers) handler(enabled);
    },
    emitPlaylists(change: PlaylistsChanged) {
      for (const handler of playlistHandlers) handler(change);
    },
    async getLibraryArtists(): Promise<LibraryArtist[]> {
      ctx.calls.push('getLibraryArtists');
      return part.libraryArtists;
    },
    async getLibrarySummary(): Promise<LibrarySummary> {
      ctx.calls.push('getLibrarySummary');
      return {
        revision: libraryRevision,
        likedCount: part.likedIds.length,
        playedCount: part.played.length,
        problem: part.problem,
      };
    },
    /** Like Rust: the change is answered with an event, once. */
    async likeTrack(trackId: string) {
      await ctx.command('likeTrack', trackId);
      if (part.likedIds.includes(trackId)) return;
      part.likedIds = [trackId, ...part.likedIds];
      part.emitLikes({
        revision: ++libraryRevision,
        trackId,
        liked: true,
        likedCount: part.likedIds.length,
      });
    },
    async unlikeTrack(trackId: string) {
      await ctx.command('unlikeTrack', trackId);
      const at = part.likedIds.indexOf(trackId);
      if (at < 0) return null;
      part.likedIds = part.likedIds.filter((id) => id !== trackId);
      unliked = { removal: ++unlikes, trackId, at };
      const { removal } = unliked;
      part.emitLikes({
        revision: ++libraryRevision,
        trackId,
        liked: false,
        likedCount: part.likedIds.length,
      });
      const row = part.rowsById.get(trackId) ?? tracks().find((one) => one.id === trackId);
      return { removal, title: row?.title ?? trackId };
    },
    async undoUnlike(removal: number) {
      await ctx.command('undoUnlike', removal);
      if (unliked?.removal !== removal) return;
      const { trackId, at } = unliked;
      unliked = null;
      if (part.likedIds.includes(trackId)) return;
      const ids = [...part.likedIds];
      ids.splice(at, 0, trackId);
      part.likedIds = ids;
      part.emitLikes({
        revision: ++libraryRevision,
        trackId,
        liked: true,
        likedCount: part.likedIds.length,
      });
    },
    async getLikedIds(trackIds: string[]): Promise<string[]> {
      part.likedAsked.push(trackIds);
      return trackIds.filter((id) => part.likedIds.includes(id));
    },
    async getLikedSlice(offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getLikedSlice');
      const rows = part.likedIds.map((id) => part.rowsById.get(id) ?? { ...tracks()[0], id });
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    async getRecentSlice(offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getRecentSlice');
      const rows = part.played;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    async getListeningStats(range: StatsRange): Promise<ListeningStats> {
      ctx.calls.push('getListeningStats');
      return (
        part.listeningStatsByRange[range] ?? {
          range,
          totalPlays: 0,
          totalListenedMs: 0,
          uniqueTracks: 0,
          services: [
            { source: 'youtube', plays: 0, listenedMs: 0 },
            { source: 'soundcloud', plays: 0, listenedMs: 0 },
            { source: 'spotify', plays: 0, listenedMs: 0 },
          ],
          topTracks: [],
          topArtists: [],
        }
      );
    },
    async getPrivateSession(): Promise<boolean> {
      ctx.calls.push('getPrivateSession');
      return part.privateSession;
    },
    async setPrivateSession(enabled: boolean): Promise<boolean> {
      await ctx.command('setPrivateSession', enabled);
      part.emitPrivateSession(enabled);
      return enabled;
    },
    async onPrivateSessionChanged(handler: (enabled: boolean) => void) {
      ctx.calls.push('onPrivateSessionChanged');
      privateSessionHandlers.add(handler);
      return () => {
        privateSessionHandlers.delete(handler);
      };
    },
    playList: (list: PlayList, position: number, trackId: string, source?: SourceKind) =>
      ctx.command('playList', list, position, trackId, ...(source ? [source] : [])),
    async onLikesChanged(handler: (change: LikesChanged) => void) {
      ctx.calls.push('onLikesChanged');
      likesHandlers.add(handler);
      return () => {
        likesHandlers.delete(handler);
      };
    },
    async onHistoryChanged(handler: (change: HistoryChanged) => void) {
      ctx.calls.push('onHistoryChanged');
      historyHandlers.add(handler);
      return () => {
        historyHandlers.delete(handler);
      };
    },
    /** Like Rust: a few of each, from the same lists the library views read. */
    async getHome(source: SourceKind | null): Promise<HomeView> {
      ctx.catalogCall('getHome');
      part.homeSources.push(source);
      const has = (row: TrackRow) => !source || row.sources.some((tag) => tag.source === source);
      const listHas = (list: PlaylistSummary) =>
        !source ||
        (list.importedFrom
          ? list.importedFrom === source
          : listOf(list.id).entries.some(has));
      const recent = part.played.filter(has).slice(0, 8);
      const liked = part.likedIds
        .map((id) => part.rowsById.get(id) ?? { ...tracks()[0], id })
        .filter(has);
      const lists = summaries().filter(listHas);
      const played = part.playedLists.flatMap((id) => lists.find((list) => list.id === id) ?? []);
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
    async getHomeRecs(): Promise<HomeRecs> {
      ctx.catalogCall('getHomeRecs');
      return part.homeRecs;
    },
    async getDiscover(source: SourceKind | null): Promise<DiscoverView> {
      ctx.catalogCall('getDiscover');
      part.discoverSources.push(source);
      const has = (row: TrackRow) => !source || row.sources.some((tag) => tag.source === source);
      const found = part.discover;
      return {
        source,
        recentSeeds: found.recentSeeds.filter(has),
        because: found.because
          .map(({ seed, tracks }) => ({ seed, tracks: tracks.filter(has) }))
          .filter(({ tracks }) => tracks.length),
        forYou: found.forYou.filter(has),
        playlists: found.playlists.filter(
          (list) =>
            !source ||
            (list.importedFrom
              ? list.importedFrom === source
              : listOf(list.id).entries.some(has)),
        ),
        rediscover: found.rediscover.filter(has),
      };
    },
    async getPlaylists(): Promise<PlaylistsChanged> {
      ctx.calls.push('getPlaylists');
      return { revision: libraryRevision, playlists: summaries(), changed: null };
    },
    async getPlaylistSlice(id: string, offset: number, limit: number): Promise<TrackSlice> {
      ctx.calls.push('getPlaylistSlice');
      part.slices.push({ id, offset, limit });
      if (part.failSlices) throw part.failSlices;
      await part.beforeSlice?.();
      const rows = listOf(id).entries;
      return { total: rows.length, offset, tracks: rows.slice(offset, offset + limit) };
    },
    async findInPlaylist(
      id: string,
      text: string,
      offset: number,
      limit: number,
    ): Promise<FoundSlice> {
      ctx.calls.push('findInPlaylist');
      part.finds.push({ id, text, offset, limit });
      // Like Rust: the answer is what the list held when it was asked.
      const words = text.toLowerCase().split(/\s+/).filter(Boolean);
      const hits = listOf(id)
        .entries.map((row, position) => ({ ...row, position }))
        .filter((row) => {
          const held = [row.title, ...row.artists, row.album ?? ''].join('\n').toLowerCase();
          return words.every((word) => held.includes(word));
        });
      await part.beforeFind?.(text);
      return { total: hits.length, offset, tracks: hits.slice(offset, offset + limit) };
    },
    async createPlaylist(name: string): Promise<PlaylistSummary> {
      await ctx.command('createPlaylist', name);
      if (!name.trim()) throw 'a playlist needs a name';
      const list = { id: `p${part.lists.length + 1}`, name: name.trim(), entries: [] };
      part.lists = [...part.lists, list];
      announcePlaylists(list.id);
      return summaryOf(list);
    },
    // The fake holds no Queue, so the playlist it makes is empty.
    async saveQueueAsPlaylist(name: string): Promise<PlaylistSummary> {
      await ctx.command('saveQueueAsPlaylist', name);
      const list = { id: `p${part.lists.length + 1}`, name: name.trim(), entries: [] };
      part.lists = [...part.lists, list];
      announcePlaylists(list.id);
      return summaryOf(list);
    },
    async renamePlaylist(id: string, name: string) {
      await ctx.command('renamePlaylist', id, name);
      listOf(id).name = name.trim();
      announcePlaylists(id);
    },
    async deletePlaylist(id: string) {
      await ctx.command('deletePlaylist', id);
      const gone = listOf(id);
      if (gone.importedFrom) {
        part.ignored = [
          { kind: gone.importedFrom, remoteId: gone.remoteId ?? gone.id, name: gone.name, ignoredAt: 1 },
          ...part.ignored,
        ];
      }
      part.lists = part.lists.filter((list) => list.id !== id);
      announcePlaylists(id);
      hooks.onPlaylistDeleted(id);
    },
    async pullPlaylistUpdates(id: string): Promise<PullPlaylistResult> {
      await ctx.command('pullPlaylistUpdates', id);
      listOf(id);
      return { added: part.pullAdded, signingIn: part.pullSigningIn };
    },
    async addToPlaylist(id: string, trackId: string) {
      await ctx.command('addToPlaylist', id, trackId);
      const row = part.rowsById.get(trackId) ?? { ...tracks()[0], id: trackId };
      listOf(id).entries.push(row);
      announcePlaylists(id);
    },
    async removeFromPlaylist(id: string, position: number, trackId: string) {
      await ctx.command('removeFromPlaylist', id, position, trackId);
      const list = listOf(id);
      if (list.entries[position]?.id !== trackId) return null;
      const [row] = list.entries.splice(position, 1);
      removed = { number: ++removals, id, position, row };
      announcePlaylists(id);
      return removals;
    },
    async undoPlaylistRemoval(removal: number) {
      await ctx.command('undoPlaylistRemoval', removal);
      if (removed?.number !== removal) return;
      const list = part.lists.find((one) => one.id === removed?.id);
      if (!list) throw 'the playlist is gone, so the song cannot be put back';
      list.entries.splice(removed.position, 0, removed.row);
      removed = null;
      announcePlaylists(list.id);
    },
    async movePlaylistEntry(id: string, from: number, to: number, trackId: string) {
      await ctx.command('movePlaylistEntry', id, from, to, trackId);
      const list = listOf(id);
      if (from === to || to < 0 || to >= list.entries.length) return;
      if (list.entries[from]?.id !== trackId) return;
      const [entry] = list.entries.splice(from, 1);
      list.entries.splice(to, 0, entry);
      announcePlaylists(id);
    },
    async setPlaylistHidden(id: string, hidden: boolean) {
      await ctx.command('setPlaylistHidden', id, hidden);
      listOf(id).hidden = hidden;
      announcePlaylists(id);
      if (hidden) hooks.onPlaylistDeleted(id);
    },
    async getHiddenPlaylists(): Promise<PlaylistSummary[]> {
      ctx.calls.push('getHiddenPlaylists');
      return part.lists.filter((list) => list.hidden).map(summaryOf);
    },
    async getIgnoredPlaylists(): Promise<IgnoredPlaylist[]> {
      ctx.calls.push('getIgnoredPlaylists');
      return [...part.ignored];
    },
    async unignorePlaylist(kind: SourceKind, remoteId: string) {
      await ctx.command('unignorePlaylist', kind, remoteId);
      part.ignored = part.ignored.filter(
        (one) => !(one.kind === kind && one.remoteId === remoteId),
      );
    },
    async onPlaylistsChanged(handler: (change: PlaylistsChanged) => void) {
      ctx.calls.push('onPlaylistsChanged');
      playlistHandlers.add(handler);
      return () => {
        playlistHandlers.delete(handler);
      };
    },
    async getArtworkColor(trackId: string): Promise<string | null> {
      part.artworkColorAsks.push(trackId);
      return part.artworkColors[trackId] ?? null;
    },
  };

  return part;
}
