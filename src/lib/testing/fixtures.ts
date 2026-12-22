// Test fixtures and initial data helpers
import type {
  AppSnapshot,
  Matching,
  PlayerState,
  QueueSlice,
  ServiceStatus,
  SoundcloudStatus,
  SoundcloudImport,
  YoutubeImport,
  SpotifyImport,
  SpotifyPlayback,
  TrackRow,
  TrackSlice,
} from '../ipc';

/** An import status that says nothing of an update. */
const NO_UPDATE = { update: false, updatable: false, changes: null };

export function soundcloudImport(
  change: Partial<SoundcloudImport> & Pick<SoundcloudImport, 'state'> = { state: 'idle' },
): SoundcloudImport {
  return { ...NO_UPDATE, revision: 0, imported: 0, read: 0, playlists: null, ...change } as SoundcloudImport;
}

export function youtubeImport(
  change: Partial<YoutubeImport> & Pick<YoutubeImport, 'state'> = { state: 'idle' },
): YoutubeImport {
  return { ...NO_UPDATE, revision: 0, imported: 0, read: 0, playlists: null, ...change } as YoutubeImport;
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
    ...NO_UPDATE,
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
    navigation: {
      route: { view: 'home' },
      queueOpen: false,
      canGoBack: false,
      canGoForward: false,
      entry: 0,
      revision: 0,
    },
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
