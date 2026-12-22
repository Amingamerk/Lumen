// The bridge the UI preview runs on: the test fake, filled with made-up songs,
// with a small player that answers commands the way Rust does, through events.
// Only the `preview-ui` Vite mode loads this; a normal build leaves it out.
import type {
  PlayerState,
  PlayList,
  QueueItem,
  QueuePlacement,
  QueueSlice,
  RepeatMode,
  SleepTimerMode,
  SleepTimerState,
  TrackRow,
} from '../lib/ipc';
import { fakeBridge } from '../lib/testing/bridge';
import { serviceStatus, soundcloudStatus } from '../lib/testing/fixtures';
import { artistsOf, sampleTrack, sampleTracks } from './sample';

/** How often the position moves on, as Rust's progress events do. */
const TICK_MS = 250;
/** Earlier than this into a song, Previous goes to the song before. */
const RESTART_MS = 3_000;
const REPEATS: RepeatMode[] = ['off', 'all', 'one'];
/** How long a pull of new songs seems to take. */
const PULL_MS = 900;

export function previewBridge() {
  const bridge = fakeBridge();
  // The fake keeps every call for tests to read; here that would only grow.
  const forget = () => {
    bridge.calls.length = 0;
    bridge.commands.length = 0;
    bridge.queueRequests.length = 0;
    bridge.historyRequests.length = 0;
  };

  // The library.
  const nightShift = sampleTracks(24, 0);
  const morningRun = sampleTracks(12, 24);
  const bigList = sampleTracks(5_000, 0, 'b');
  const imported = sampleTracks(40, 36);
  bridge.lists = [
    { id: 'night-shift', name: 'Night shift', entries: nightShift },
    { id: 'morning-run', name: 'Morning run', entries: morningRun },
    { id: 'big-list', name: 'Everything (5,000 songs)', entries: bigList },
    { id: 'imported-mix', name: 'Weekly finds', entries: imported, importedFrom: 'spotify' },
  ];
  // Reading an imported playlist at its service takes a moment; two songs come.
  const pullPlaylistUpdates = bridge.pullPlaylistUpdates;
  bridge.pullPlaylistUpdates = async (id) => {
    const answer = await pullPlaylistUpdates(id);
    await new Promise((done) => setTimeout(done, PULL_MS));
    return answer;
  };
  const library = [...nightShift, ...morningRun, ...imported];
  for (const row of [...library, ...bigList]) bridge.rowsById.set(row.id, row);
  bridge.likedIds = library.filter((_, at) => at % 3 === 0).map((row) => row.id);
  bridge.played = library.slice(4, 24);
  bridge.playedLists = ['night-shift', 'imported-mix'];
  bridge.libraryArtists = artistsOf(library);
  const because = sampleTracks(10, 80);
  const more = sampleTracks(10, 90);
  bridge.homeRecs = {
    because: { seed: nightShift[0].title, tracks: because },
    more,
    rediscover: library.slice(30, 40),
  };
  for (const row of [...because, ...more]) {
    bridge.rowsById.set(row.id, row);
  }
  bridge.discover = {
    source: null,
    recentSeeds: bridge.played.slice(0, 8),
    because: [
      { seed: nightShift[0].title, tracks: because.slice(0, 8) },
      { seed: morningRun[0].title, tracks: library.slice(12, 20) },
    ],
    forYou: more,
    playlists: bridge.lists.map((list) => ({
      id: list.id,
      name: list.name,
      trackCount: list.entries.length,
      durationMs: list.entries.reduce((sum, row) => sum + row.durationMs, 0),
      withoutLength: 0,
      coverTrack: null,
      importedFrom: list.importedFrom ?? null,
    })),
    rediscover: library.slice(30, 38),
  };

  // Songs like the one playing, for the Related tab.
  bridge.answerRelated = (trackId) => sampleTracks(12, 60, 'r').filter((row) => row.id !== trackId);

  // Sample synced lyrics and cross-service listening stats for UI preview.
  bridge.answerLyrics = (trackId) => ({
    trackId,
    status: 'synced',
    synced: [
      { timeMs: 0, text: 'Streetlights humming down the wet avenue' },
      { timeMs: 4_500, text: 'Every window holding amber and blue' },
      { timeMs: 9_000, text: 'Keep the engine low while the harbour turns' },
      { timeMs: 14_000, text: 'Watching where the distant signal burns' },
      { timeMs: 20_000, text: 'Hold the tempo steady through the night' },
      { timeMs: 26_000, text: 'Drifting past the bridge into the quiet light' },
    ],
    plain: null,
    source: 'LRCLIB',
  });
  const topTracks = nightShift.slice(0, 6);
  const topArtists = artistsOf(library).slice(0, 6);
  bridge.listeningStatsByRange = {
    week: {
      range: 'week',
      totalPlays: 42,
      totalListenedMs: 148 * 60_000,
      uniqueTracks: 19,
      services: [
        { source: 'youtube', plays: 22, listenedMs: 78 * 60_000 },
        { source: 'soundcloud', plays: 11, listenedMs: 39 * 60_000 },
        { source: 'spotify', plays: 9, listenedMs: 31 * 60_000 },
      ],
      topTracks: topTracks.map((track, idx) => ({
        track,
        plays: 10 - idx,
        listenedMs: (10 - idx) * 210_000,
      })),
      topArtists: topArtists.map((artist, idx) => ({
        name: artist.name,
        plays: 12 - idx,
        listenedMs: (12 - idx) * 240_000,
        coverTrack: artist.coverTrack,
      })),
    },
    month: {
      range: 'month',
      totalPlays: 168,
      totalListenedMs: 590 * 60_000,
      uniqueTracks: 54,
      services: [
        { source: 'youtube', plays: 86, listenedMs: 302 * 60_000 },
        { source: 'soundcloud', plays: 46, listenedMs: 162 * 60_000 },
        { source: 'spotify', plays: 36, listenedMs: 126 * 60_000 },
      ],
      topTracks: topTracks.map((track, idx) => ({
        track,
        plays: 24 - idx * 2,
        listenedMs: (24 - idx * 2) * 210_000,
      })),
      topArtists: topArtists.map((artist, idx) => ({
        name: artist.name,
        plays: 31 - idx * 3,
        listenedMs: (31 - idx * 3) * 240_000,
        coverTrack: artist.coverTrack,
      })),
    },
    all: {
      range: 'all',
      totalPlays: 412,
      totalListenedMs: 1_435 * 60_000,
      uniqueTracks: 112,
      services: [
        { source: 'youtube', plays: 214, listenedMs: 748 * 60_000 },
        { source: 'soundcloud', plays: 108, listenedMs: 376 * 60_000 },
        { source: 'spotify', plays: 90, listenedMs: 311 * 60_000 },
      ],
      topTracks: topTracks.map((track, idx) => ({
        track,
        plays: 48 - idx * 4,
        listenedMs: (48 - idx * 4) * 210_000,
      })),
      topArtists: topArtists.map((artist, idx) => ({
        name: artist.name,
        plays: 64 - idx * 5,
        listenedMs: (64 - idx * 5) * 240_000,
        coverTrack: artist.coverTrack,
      })),
    },
  };

  // The services.
  bridge.accountStatus = 'connected';
  bridge.youtubeStatus = serviceStatus({ check: 'verified' });
  bridge.soundcloud = soundcloudStatus({ account: 'connected', name: 'preview listener' });

  // The player.
  let queue: TrackRow[] = nightShift.slice();
  let keys: number[] = queue.map((_, at) => at + 1);
  let nextKey = queue.length + 1;
  let clears = 0;
  /** What the latest Clear queue dropped, and the entry it was behind. */
  let cleared: { number: number; behind: number; songs: TrackRow[]; keys: number[] } | null = null;
  let index = 0;
  let status: PlayerState['status'] = 'playing';
  let positionMs = 0;
  let volume = 80;
  let shuffle = false;
  let repeat: RepeatMode = 'off';
  let revision = 1;
  let queueRevision = 1;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let sleepTimeout: ReturnType<typeof setTimeout> | null = null;
  let sleepState: SleepTimerState = { kind: 'off' };

  function state(): PlayerState {
    const track = queue[index] ?? null;
    return {
      revision,
      status: track ? status : 'idle',
      current: track ? { key: keys[index], track, autoplay: false, alone: false } : null,
      positionMs,
      durationMs: track?.durationMs ?? 0,
      volume,
      canNext: index < queue.length - 1 || repeat === 'all',
      canPrevious: index > 0 || positionMs > RESTART_MS,
      upcoming: Math.max(0, queue.length - index - 1),
      history: index,
      queueRevision,
      shuffle,
      repeat,
      error: null,
      skipped: null,
      service: null,
    };
  }

  function announce(queueChanged = false) {
    revision += 1;
    if (queueChanged) queueRevision += 1;
    bridge.snapshotState = state();
    bridge.emitPlayer(bridge.snapshotState);
    forget();
    schedule();
  }

  function schedule() {
    if (timer !== null) clearTimeout(timer);
    timer = null;
    if (status !== 'playing' || !queue[index]) return;
    timer = setTimeout(() => {
      timer = null;
      positionMs += TICK_MS;
      if (positionMs >= queue[index].durationMs) {
        finished();
        return;
      }
      bridge.emitPosition({ revision, positionMs });
      schedule();
    }, TICK_MS);
  }

  function finished() {
    positionMs = 0;
    if (sleepState.kind === 'endOfTrack') {
      sleepState = { kind: 'off' };
      status = 'ended';
      bridge.emitSleepTimer(sleepState);
      announce();
      return;
    }
    if (repeat === 'one') {
      announce();
    } else if (index < queue.length - 1) {
      index += 1;
      announce(true);
    } else if (repeat === 'all') {
      index = 0;
      announce(true);
    } else {
      status = 'ended';
      announce();
    }
  }

  function playFrom(songs: TrackRow[], at: number) {
    queue = songs.slice();
    keys = queue.map(() => nextKey++);
    index = Math.max(0, Math.min(at, queue.length - 1));
    positionMs = 0;
    status = 'playing';
    announce(true);
  }

  function slice(items: QueueItem[], offset: number, limit: number): QueueSlice {
    return { queueRevision, offset, total: items.length, items: items.slice(offset, offset + limit) };
  }

  const item = (at: number): QueueItem => ({ key: keys[at], track: queue[at], autoplay: false });

  function rowsOf(list: PlayList): TrackRow[] {
    switch (list.kind) {
      case 'playlist':
        return bridge.lists.find((entry) => entry.id === list.id)?.entries ?? [];
      case 'liked':
        return bridge.likedIds.flatMap((id) => bridge.rowsById.get(id) ?? []);
      case 'recent':
        return bridge.played;
      case 'row':
        return list.ids.flatMap((id) => bridge.rowsById.get(id) ?? []);
      default:
        return imported;
    }
  }

  function rowFor(trackId: string): TrackRow {
    return bridge.rowsById.get(trackId) ?? { ...sampleTrack(0), id: trackId };
  }

  bridge.snapshotState = state();
  bridge.answerQueue = (offset, limit) =>
    slice(queue.slice(index + 1).map((_, at) => item(index + 1 + at)), offset, limit);
  bridge.answerHistory = (offset, limit) =>
    slice(
      queue
        .slice(0, index)
        .map((_, at) => item(at))
        .reverse(),
      offset,
      limit,
    );

  Object.assign(bridge, {
    async togglePlay() {
      if (!queue[index]) return;
      if (status === 'ended') positionMs = 0;
      status = status === 'playing' ? 'paused' : 'playing';
      announce();
    },
    async nextTrack() {
      if (index < queue.length - 1) index += 1;
      else if (repeat === 'all') index = 0;
      else return;
      positionMs = 0;
      status = 'playing';
      announce(true);
    },
    async previousTrack() {
      if (positionMs <= RESTART_MS && index > 0) index -= 1;
      positionMs = 0;
      status = 'playing';
      announce(true);
    },
    async seek(to: number) {
      positionMs = Math.max(0, Math.min(to, queue[index]?.durationMs ?? 0));
      announce();
    },
    async seekBy(delta: number) {
      positionMs = Math.max(0, Math.min(positionMs + delta, queue[index]?.durationMs ?? 0));
      announce();
    },
    async setVolume(to: number) {
      volume = Math.max(0, Math.min(100, Math.round(to)));
      announce();
    },
    async changeVolume(delta: number) {
      volume = Math.max(0, Math.min(100, volume + delta));
      announce();
    },
    async toggleShuffle() {
      shuffle = !shuffle;
      announce();
    },
    async cycleRepeat() {
      repeat = REPEATS[(REPEATS.indexOf(repeat) + 1) % REPEATS.length];
      announce();
    },
    async playList(list: PlayList, position: number, trackId: string) {
      const rows = rowsOf(list);
      const at = rows[position]?.id === trackId ? position : rows.findIndex((row) => row.id === trackId);
      if (at < 0) playFrom([rowFor(trackId)], 0);
      else playFrom(rows, at);
    },
    async playHitPage(id: string, position: number, trackId: string, _source?: unknown, album?: string) {
      const listed = bridge.pages[id]?.tracks ?? [];
      const rows = album === undefined ? listed : listed.filter((row) => row.album === album);
      const at = rows[position]?.id === trackId ? position : rows.findIndex((row) => row.id === trackId);
      if (at >= 0) playFrom(rows, at);
    },
    async playSearchResult(trackId: string) {
      playFrom([rowFor(trackId)], 0);
    },
    async startRadio(trackId: string) {
      playFrom([rowFor(trackId), ...sampleTracks(15, 120)], 0);
      return null;
    },
    async jumpToQueueEntry(key: number) {
      const at = keys.indexOf(key);
      if (at < 0) return;
      index = at;
      positionMs = 0;
      status = 'playing';
      announce(true);
    },
    async removeQueueEntry(key: number) {
      const at = keys.indexOf(key);
      if (at < 0 || at === index) return;
      queue.splice(at, 1);
      keys.splice(at, 1);
      if (at < index) index -= 1;
      announce(true);
    },
    async moveQueueEntry(key: number, before: number | null) {
      const from = keys.indexOf(key);
      if (from <= index) return;
      const [row] = queue.splice(from, 1);
      keys.splice(from, 1);
      const to = before === null ? queue.length : keys.indexOf(before);
      if (to <= index) {
        queue.splice(from, 0, row);
        keys.splice(from, 0, key);
        return;
      }
      queue.splice(to, 0, row);
      keys.splice(to, 0, key);
      announce(true);
    },
    async queueTrack(trackId: string, placement: QueuePlacement) {
      const at = placement === 'next' ? index + 1 : queue.length;
      queue.splice(at, 0, rowFor(trackId));
      keys.splice(at, 0, nextKey++);
      announce(true);
    },
    async clearQueue() {
      if (queue.length <= index + 1) return null;
      cleared = {
        number: ++clears,
        behind: keys[index],
        songs: queue.slice(index + 1),
        keys: keys.slice(index + 1),
      };
      queue = queue.slice(0, index + 1);
      keys = keys.slice(0, index + 1);
      announce(true);
      return clears;
    },
    async undoClearQueue(number: number) {
      const same = keys[index] === cleared?.behind && queue.length === index + 1;
      if (!cleared || cleared.number !== number || !same) return false;
      queue = [...queue, ...cleared.songs];
      keys = [...keys, ...cleared.keys];
      cleared = null;
      announce(true);
      return true;
    },
    async getSleepTimer(): Promise<SleepTimerState> {
      return sleepState;
    },
    async setSleepTimer(mode: SleepTimerMode): Promise<SleepTimerState> {
      if (sleepTimeout !== null) {
        clearTimeout(sleepTimeout);
        sleepTimeout = null;
      }
      if (mode.kind === 'duration') {
        const delayMs = mode.minutes * 60_000;
        sleepState = { kind: 'until', endsAtMs: Date.now() + delayMs };
        sleepTimeout = setTimeout(() => {
          sleepTimeout = null;
          if (status === 'playing') {
            status = 'paused';
            announce();
          }
          sleepState = { kind: 'off' };
          bridge.emitSleepTimer(sleepState);
        }, delayMs);
      } else {
        sleepState = mode;
      }
      bridge.emitSleepTimer(sleepState);
      return sleepState;
    },
  });

  // `?mini` in the address opens the preview as the mini player; there is no
  // tray here to turn it on.
  bridge.miniPlayer = new URLSearchParams(globalThis.location?.search ?? '').has('mini');

  schedule();
  forget();

  return Object.assign(bridge, {
    /** Stops the clock, for tests. */
    dispose() {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      if (sleepTimeout !== null) clearTimeout(sleepTimeout);
      sleepTimeout = null;
    },
  });
}
