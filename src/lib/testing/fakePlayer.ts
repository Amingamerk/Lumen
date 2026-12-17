import type { PlayerPosition, PlayerState, QueuePlacement, QueueSlice, SourceKind } from '../ipc';
import type { FakeContext } from './fakeContext';
import { idleState, queueSlice } from './fixtures';

export function createFakePlayer(ctx: FakeContext) {
  const playerHandlers = new Set<(state: PlayerState) => void>();
  const positionHandlers = new Set<(position: PlayerPosition) => void>();
  const adSkippedHandlers = new Set<() => void>();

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
    /** What `startRadio` says. */
    radioNotice: null as string | null,
    get playerListeners() {
      return playerHandlers.size + positionHandlers.size + adSkippedHandlers.size;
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
    jumpToQueueEntry: (key: number) => ctx.command('jumpToQueueEntry', key),
    removeQueueEntry: (key: number) => ctx.command('removeQueueEntry', key),
    clearQueue: () => ctx.command('clearQueue'),
    toggleQueue: () => ctx.command('toggleQueue'),
  };

  return part;
}
