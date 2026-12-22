import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { SourceKind, TrackRow } from './types';

// Playback. Mirrors src-tauri/src/audio/state.rs.

export type PlaybackStatus =
  | 'idle'
  | 'loading'
  | 'playing'
  | 'paused'
  | 'reconnecting'
  | 'ended'
  | 'error';

/** How far a song has come while it is not heard yet. */
export type LoadingStage =
  | { stage: 'resolving' }
  /** The stream's URL does not work before this Unix time. */
  | { stage: 'waiting'; readyAtMs: number }
  | { stage: 'opening' };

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
  /** Set while loading or reconnecting only. */
  loadingStage?: LoadingStage | null;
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

/** One audio output device reported by libmpv. */
export interface AudioDevice {
  name: string;
  description: string;
}

/**
 * The six-band equalizer Rust persists and applies in libmpv. Bands run from 60 Hz to
 * 15 kHz, in dB from -12 to +12. Must match `lumen_core::audio::Equalizer`.
 */
export interface Equalizer {
  enabled: boolean;
  /** A preset name, or `Custom` once a band was moved by hand. */
  preset: string;
  /** Six gains in dB, one per band of `EQUALIZER_BANDS`. */
  bands: number[];
}

/** Rust-owned sleep timer state mirrored through `sleep-timer-changed`. */
export type SleepTimerState =
  | { kind: 'off' }
  | { kind: 'endOfTrack' }
  | { kind: 'until'; endsAtMs: number };

/** Sleep timer configuration requested by the UI. */
export type SleepTimerMode =
  | { kind: 'off' }
  | { kind: 'endOfTrack' }
  | { kind: 'duration'; minutes: number };

/** One timed lyric line parsed from LRC in Rust. Mirrors src-tauri/src/lyrics/lrc.rs. */
export interface LyricLine {
  timeMs: number;
  text: string;
}

export type LyricsStatus = 'synced' | 'plain' | 'instrumental' | 'notFound';

/** Parsed lyrics payload returned from Rust. Mirrors src-tauri/src/lyrics/mod.rs. */
export interface TrackLyrics {
  trackId: string;
  status: LyricsStatus;
  synced: LyricLine[];
  plain: string | null;
  source: string | null;
}

export interface PlayerBridge {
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
  playHitPage(
    id: string,
    position: number,
    trackId: string,
    source?: SourceKind,
    album?: string,
  ): Promise<void>;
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
   * The songs like this one, for the Related tab. Rust keeps them in the library and
   * leaves the Queue alone; a kept answer sends nothing to any service.
   */
  getRelatedTracks(trackId: string): Promise<TrackRow[]>;
  /**
   * Plays a queue entry now. An upcoming one passes over those before it; a played
   * one plays again, and everything after it stays queued.
   */
  jumpToQueueEntry(key: number): Promise<void>;
  /** Takes one upcoming entry out. The playing one is refused. */
  removeQueueEntry(key: number): Promise<void>;
  /** Drops every upcoming entry. The playing song carries on. */
  clearQueue(): Promise<number | null>;
  /** `false` when the queue has moved on since, and nothing was put back. */
  undoClearQueue(number: number): Promise<boolean>;
  toggleShuffle(): Promise<void>;
  /** Off, all, one, and off again. */
  cycleRepeat(): Promise<void>;
  toggleQueue(): Promise<void>;
  getLoudnessNormalization(): Promise<boolean>;
  setLoudnessNormalization(enabled: boolean): Promise<boolean>;
  getEqualizer(): Promise<Equalizer>;
  /** Saves and applies the equalizer; answers what was applied, clamped to -12..+12 dB. */
  setEqualizer(equalizer: Equalizer): Promise<Equalizer>;
  /** Seconds the end of a song fades into the next one; 0 is off. */
  getCrossfade(): Promise<number>;
  /** Saves and applies the crossfade; answers what was applied, held to 0..12 seconds. */
  setCrossfade(secs: number): Promise<number>;
  getAudioDevices(): Promise<AudioDevice[]>;
  getAudioDevice(): Promise<string>;
  setAudioDevice(name: string): Promise<string>;
  onAudioDeviceChanged(handler: (name: string) => void): Promise<() => void>;
  getSleepTimer(): Promise<SleepTimerState>;
  setSleepTimer(mode: SleepTimerMode): Promise<SleepTimerState>;
  onSleepTimerChanged(handler: (state: SleepTimerState) => void): Promise<() => void>;
  /** Synced or plain lyrics for a track from SQLite cache or LRCLIB via Rust. */
  getLyrics(trackId: string): Promise<TrackLyrics>;
  onPlayerChanged(handler: (state: PlayerState) => void): Promise<() => void>;
  onPlayerPosition(handler: (position: PlayerPosition) => void): Promise<() => void>;
  /** Lumen left a Spotify song for its match because Spotify's player showed an ad. */
  onSpotifyAdSkipped(handler: () => void): Promise<() => void>;
}

/** Must match the names in src-tauri/src/ipc/player/. */
const PLAYER_CHANGED = 'player-changed';
const PLAYER_POSITION = 'player-position';
/** Must match the name in src-tauri/src/ipc/spotify_player.rs. */
const SPOTIFY_AD_SKIPPED = 'spotify-ad-skipped';
/** Must match the name in src-tauri/src/ipc/audio_settings.rs. */
const AUDIO_DEVICE_CHANGED = 'audio-device-changed';
/** Must match the name in src-tauri/src/ipc/sleep_timer.rs. */
const SLEEP_TIMER_CHANGED = 'sleep-timer-changed';

export const playerBridge: PlayerBridge = {
  getPlayerState: () => invoke<PlayerState>('get_player_state'),
  getQueue: (offset, limit) => invoke<QueueSlice>('get_queue', { offset, limit }),
  getQueueHistory: (offset, limit) =>
    invoke<QueueSlice>('get_queue_history', { offset, limit }),
  playSearchResult: (trackId, source) => invoke('play_search_result', { trackId, source }),
  playHitPage: (id, position, trackId, source, album) =>
    invoke('play_hit_page', { id, position, trackId, source, album }),
  togglePlay: () => invoke('toggle_play'),
  switchSource: (source) => invoke('switch_source', { source }),
  nextTrack: () => invoke('next_track'),
  previousTrack: () => invoke('previous_track'),
  seek: (positionMs) => invoke('seek', { positionMs }),
  seekBy: (deltaMs) => invoke('seek_by', { deltaMs }),
  setVolume: (volume) => invoke('set_volume', { volume }),
  changeVolume: (delta) => invoke('change_volume', { delta }),
  moveQueueEntry: (key, before) => invoke('move_queue_entry', { key, before }),
  queueTrack: (trackId, placement) => invoke('queue_track', { trackId, placement }),
  startRadio: (trackId) => invoke<string | null>('start_radio', { trackId }),
  getRelatedTracks: (trackId) => invoke<TrackRow[]>('get_related_tracks', { trackId }),
  jumpToQueueEntry: (key) => invoke('jump_to_queue_entry', { key }),
  removeQueueEntry: (key) => invoke('remove_queue_entry', { key }),
  clearQueue: () => invoke('clear_queue'),
  undoClearQueue: (number) => invoke('undo_clear_queue', { number }),
  toggleShuffle: () => invoke('toggle_shuffle'),
  cycleRepeat: () => invoke('cycle_repeat'),
  toggleQueue: () => invoke('toggle_queue'),
  getLoudnessNormalization: () => invoke<boolean>('get_loudness_normalization'),
  setLoudnessNormalization: (enabled) =>
    invoke<boolean>('set_loudness_normalization', { enabled }),
  getEqualizer: () => invoke<Equalizer>('get_equalizer'),
  setEqualizer: (equalizer) => invoke<Equalizer>('set_equalizer', { equalizer }),
  getCrossfade: () => invoke<number>('get_crossfade'),
  setCrossfade: (secs) => invoke<number>('set_crossfade', { secs }),
  getAudioDevices: () => invoke<AudioDevice[]>('get_audio_devices'),
  getAudioDevice: () => invoke<string>('get_audio_device'),
  setAudioDevice: (name) => invoke<string>('set_audio_device', { name }),
  onAudioDeviceChanged: (handler) =>
    listen<string>(AUDIO_DEVICE_CHANGED, (event) => handler(event.payload)),
  getSleepTimer: () => invoke<SleepTimerState>('get_sleep_timer'),
  setSleepTimer: (mode) => invoke<SleepTimerState>('set_sleep_timer', { mode }),
  onSleepTimerChanged: (handler) =>
    listen<SleepTimerState>(SLEEP_TIMER_CHANGED, (event) => handler(event.payload)),
  getLyrics: (trackId) => invoke<TrackLyrics>('get_lyrics', { trackId }),
  onPlayerChanged: (handler) =>
    listen<PlayerState>(PLAYER_CHANGED, (event) => handler(event.payload)),
  onPlayerPosition: (handler) =>
    listen<PlayerPosition>(PLAYER_POSITION, (event) => handler(event.payload)),
  onSpotifyAdSkipped: (handler) => listen(SPOTIFY_AD_SKIPPED, () => handler()),
};
