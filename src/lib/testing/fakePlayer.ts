import type {
  AudioDevice,
  Equalizer,
  PlayerPosition,
  PlayerState,
  QueuePlacement,
  QueueSlice,
  SleepTimerMode,
  SleepTimerState,
  SourceKind,
  TrackLyrics,
  TrackRow,
} from '../ipc';
import type { FakeContext } from './fakeContext';
import { idleState, queueSlice } from './fixtures';

export function createFakePlayer(ctx: FakeContext) {
  const playerHandlers = new Set<(state: PlayerState) => void>();
  const positionHandlers = new Set<(position: PlayerPosition) => void>();
  const adSkippedHandlers = new Set<() => void>();
  const audioDeviceHandlers = new Set<(name: string) => void>();
  const sleepTimerHandlers = new Set<(state: SleepTimerState) => void>();

  const part = {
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
    /** What `getRelatedTracks` answers, by track id. */
    relatedByTrack: {} as Record<string, TrackRow[]>,
    /** Optional custom related handler for tests (e.g. loading or error states). */
    answerRelated: null as ((trackId: string) => TrackRow[] | Promise<TrackRow[]>) | null,
    /** What `startRadio` says. */
    radioNotice: null as string | null,
    /** What `clearQueue` answers: the number of its undo. */
    clearedNumber: 1 as number | null,
    /** What `undoClearQueue` answers. */
    undoClearAnswer: true,
    loudnessNormalization: false,
    equalizer: {
      enabled: false,
      preset: 'Flat',
      bands: [0, 0, 0, 0, 0, 0],
    } as Equalizer,
    crossfadeSecs: 0,
    audioDevice: 'auto',
    audioDevices: [
      { name: 'auto', description: 'Autoselect device' },
      { name: 'wasapi/{speakers}', description: 'Speakers (Realtek)' },
      { name: 'wasapi/{headphones}', description: 'Headphones (USB DAC)' },
    ] as AudioDevice[],
    sleepTimer: { kind: 'off' } as SleepTimerState,
    /** Canned lyrics responses by track id for tests and preview. */
    lyricsByTrack: {} as Record<string, TrackLyrics>,
    /** Optional custom lyrics handler for tests (e.g. loading or error states). */
    answerLyrics: null as ((trackId: string) => TrackLyrics | Promise<TrackLyrics>) | null,
    get playerListeners() {
      return (
        playerHandlers.size +
        positionHandlers.size +
        adSkippedHandlers.size +
        audioDeviceHandlers.size +
        sleepTimerHandlers.size
      );
    },
    emitPlayer(state: PlayerState) {
      for (const handler of playerHandlers) handler(state);
    },
    emitPosition(position: PlayerPosition) {
      for (const handler of positionHandlers) handler(position);
    },
    emitSpotifyAdSkipped() {
      for (const handler of adSkippedHandlers) handler();
    },
    emitAudioDevice(name: string) {
      part.audioDevice = name;
      for (const handler of audioDeviceHandlers) handler(name);
    },
    emitSleepTimer(state: SleepTimerState) {
      part.sleepTimer = state;
      for (const handler of sleepTimerHandlers) handler(state);
    },
    async onPlayerChanged(handler: (state: PlayerState) => void) {
      ctx.calls.push('onPlayerChanged');
      playerHandlers.add(handler);
      return () => {
        playerHandlers.delete(handler);
      };
    },
    async onPlayerPosition(handler: (position: PlayerPosition) => void) {
      ctx.calls.push('onPlayerPosition');
      positionHandlers.add(handler);
      return () => {
        positionHandlers.delete(handler);
      };
    },
    async onSpotifyAdSkipped(handler: () => void) {
      ctx.calls.push('onSpotifyAdSkipped');
      adSkippedHandlers.add(handler);
      return () => {
        adSkippedHandlers.delete(handler);
      };
    },
    async getPlayerState(): Promise<PlayerState> {
      ctx.calls.push('getPlayerState');
      return part.snapshotState;
    },
    async getQueue(offset: number, limit: number): Promise<QueueSlice> {
      part.queueRequests.push({ offset, limit });
      return part.answerQueue(offset, limit);
    },
    async getQueueHistory(offset: number, limit: number): Promise<QueueSlice> {
      part.historyRequests.push({ offset, limit });
      return part.answerHistory(offset, limit);
    },
    playHitPage: (
      id: string,
      position: number,
      trackId: string,
      source?: SourceKind,
      album?: string,
    ) =>
      ctx.command(
        'playHitPage',
        id,
        position,
        trackId,
        ...(album !== undefined ? [source, album] : source ? [source] : []),
      ),
    playSearchResult: (trackId: string, source?: SourceKind) =>
      ctx.command('playSearchResult', trackId, ...(source ? [source] : [])),
    togglePlay: () => ctx.command('togglePlay'),
    switchSource: (source: SourceKind) => ctx.command('switchSource', source),
    nextTrack: () => ctx.command('nextTrack'),
    previousTrack: () => ctx.command('previousTrack'),
    seek: (positionMs: number) => ctx.command('seek', positionMs),
    seekBy: (deltaMs: number) => ctx.command('seekBy', deltaMs),
    setVolume: (volume: number) => ctx.command('setVolume', volume),
    changeVolume: (delta: number) => ctx.command('changeVolume', delta),
    toggleShuffle: () => ctx.command('toggleShuffle'),
    cycleRepeat: () => ctx.command('cycleRepeat'),
    moveQueueEntry: (key: number, before: number | null) =>
      ctx.command('moveQueueEntry', key, before),
    queueTrack: (trackId: string, placement: QueuePlacement) =>
      ctx.command('queueTrack', trackId, placement),
    async startRadio(trackId: string): Promise<string | null> {
      await ctx.command('startRadio', trackId);
      return part.radioNotice;
    },
    async getRelatedTracks(trackId: string): Promise<TrackRow[]> {
      await ctx.command('getRelatedTracks', trackId);
      if (part.answerRelated) return part.answerRelated(trackId);
      return part.relatedByTrack[trackId] ?? [];
    },
    jumpToQueueEntry: (key: number) => ctx.command('jumpToQueueEntry', key),
    removeQueueEntry: (key: number) => ctx.command('removeQueueEntry', key),
    async clearQueue(): Promise<number | null> {
      await ctx.command('clearQueue');
      return part.clearedNumber;
    },
    async undoClearQueue(number: number): Promise<boolean> {
      await ctx.command('undoClearQueue', number);
      return part.undoClearAnswer;
    },
    toggleQueue: () => ctx.command('toggleQueue'),
    async getLoudnessNormalization(): Promise<boolean> {
      ctx.calls.push('getLoudnessNormalization');
      return part.loudnessNormalization;
    },
    async setLoudnessNormalization(enabled: boolean): Promise<boolean> {
      await ctx.command('setLoudnessNormalization', enabled);
      part.loudnessNormalization = enabled;
      return enabled;
    },
    async getEqualizer(): Promise<Equalizer> {
      ctx.calls.push('getEqualizer');
      return { ...part.equalizer, bands: [...part.equalizer.bands] };
    },
    async setEqualizer(equalizer: Equalizer): Promise<Equalizer> {
      await ctx.command('setEqualizer', equalizer);
      // Rust clamps every band to -12..+12 dB in steps of 0.1.
      part.equalizer = {
        ...equalizer,
        bands: equalizer.bands.map((gain) =>
          Number.isFinite(gain) ? Math.round(Math.min(12, Math.max(-12, gain)) * 10) / 10 : 0,
        ),
      };
      return { ...part.equalizer, bands: [...part.equalizer.bands] };
    },
    async getCrossfade(): Promise<number> {
      ctx.calls.push('getCrossfade');
      return part.crossfadeSecs;
    },
    async setCrossfade(secs: number): Promise<number> {
      await ctx.command('setCrossfade', secs);
      // Rust holds the crossfade to whole seconds from 0 to 12.
      part.crossfadeSecs = Number.isFinite(secs) ? Math.min(12, Math.max(0, Math.round(secs))) : 0;
      return part.crossfadeSecs;
    },
    async getAudioDevices(): Promise<AudioDevice[]> {
      ctx.calls.push('getAudioDevices');
      return part.audioDevices.map((device) => ({ ...device }));
    },
    async getAudioDevice(): Promise<string> {
      ctx.calls.push('getAudioDevice');
      return part.audioDevice;
    },
    async setAudioDevice(name: string): Promise<string> {
      await ctx.command('setAudioDevice', name);
      part.emitAudioDevice(name);
      return name;
    },
    async onAudioDeviceChanged(handler: (name: string) => void) {
      ctx.calls.push('onAudioDeviceChanged');
      audioDeviceHandlers.add(handler);
      return () => {
        audioDeviceHandlers.delete(handler);
      };
    },
    async getSleepTimer(): Promise<SleepTimerState> {
      ctx.calls.push('getSleepTimer');
      return part.sleepTimer;
    },
    async setSleepTimer(mode: SleepTimerMode): Promise<SleepTimerState> {
      await ctx.command('setSleepTimer', mode);
      const next: SleepTimerState =
        mode.kind === 'duration'
          ? { kind: 'until', endsAtMs: Date.now() + mode.minutes * 60_000 }
          : mode;
      part.emitSleepTimer(next);
      return next;
    },
    async onSleepTimerChanged(handler: (state: SleepTimerState) => void) {
      ctx.calls.push('onSleepTimerChanged');
      sleepTimerHandlers.add(handler);
      return () => {
        sleepTimerHandlers.delete(handler);
      };
    },
    async getLyrics(trackId: string): Promise<TrackLyrics> {
      ctx.calls.push('getLyrics');
      if (part.answerLyrics) return part.answerLyrics(trackId);
      return (
        part.lyricsByTrack[trackId] ?? {
          trackId,
          status: 'notFound',
          synced: [],
          plain: null,
          source: null,
        }
      );
    },
  };

  return part;
}
