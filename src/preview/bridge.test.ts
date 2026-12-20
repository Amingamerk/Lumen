import { afterEach, describe, expect, it, vi } from 'vitest';
import type { PlayerPosition, PlayerState } from '../lib/ipc';
import { previewBridge } from './bridge';

let bridge: ReturnType<typeof previewBridge>;

function watch() {
  const states: PlayerState[] = [];
  const positions: PlayerPosition[] = [];
  void bridge.onPlayerChanged((state) => states.push(state));
  void bridge.onPlayerPosition((position) => positions.push(position));
  return { states, positions, last: () => states[states.length - 1] };
}

afterEach(() => {
  bridge?.dispose();
  vi.useRealTimers();
});

describe('previewBridge', () => {
  it('starts with a library, connected services and a song playing', async () => {
    bridge = previewBridge();
    const { playlists } = await bridge.getPlaylists();
    expect(playlists.length).toBeGreaterThanOrEqual(3);
    expect(playlists.some((list) => list.trackCount >= 5000)).toBe(true);
    expect(await bridge.getAccountStatus()).toBe('connected');
    expect((await bridge.getSoundcloudStatus()).account).toBe('connected');
    const state = await bridge.getPlayerState();
    expect(state.status).toBe('playing');
    expect(state.current?.track.title).toBeTruthy();
    expect(state.upcoming).toBeGreaterThan(0);
    const queue = await bridge.getQueue(0, 50);
    expect(queue.total).toBe(state.upcoming);
    expect((await bridge.getLibrarySummary()).likedCount).toBeGreaterThan(0);
  });

  it('shows no pictures, so nothing is asked of the art protocol', async () => {
    bridge = previewBridge();
    const { playlists } = await bridge.getPlaylists();
    const slice = await bridge.getPlaylistSlice(playlists[0].id, 0, 100);
    expect(slice.tracks.every((row) => !row.hasArt)).toBe(true);
  });

  it('pauses and plays again', async () => {
    bridge = previewBridge();
    const { last } = watch();
    await bridge.togglePlay();
    expect(last().status).toBe('paused');
    await bridge.togglePlay();
    expect(last().status).toBe('playing');
  });

  it('moves to the next song and back', async () => {
    bridge = previewBridge();
    const first = (await bridge.getPlayerState()).current?.track.id;
    const next = (await bridge.getQueue(0, 1)).items[0].track.id;
    const { last } = watch();
    await bridge.nextTrack();
    expect(last().current?.track.id).toBe(next);
    expect(last().history).toBe(1);
    await bridge.previousTrack();
    expect(last().current?.track.id).toBe(first);
  });

  it('plays a playlist from the row asked for', async () => {
    bridge = previewBridge();
    const { playlists } = await bridge.getPlaylists();
    const list = playlists[1];
    const rows = (await bridge.getPlaylistSlice(list.id, 0, 10)).tracks;
    const { last } = watch();
    await bridge.playList({ kind: 'playlist', id: list.id }, 2, rows[2].id);
    expect(last().current?.track.id).toBe(rows[2].id);
    expect(last().status).toBe('playing');
    expect((await bridge.getQueue(0, 1)).items[0].track.id).toBe(rows[3].id);
  });

  it('plays a hit page as the queue, or one album on it', async () => {
    bridge = previewBridge();
    const row = (n: number, album: string | null) => ({
      id: `p${n}`,
      title: `Page song ${n}`,
      artists: ['Ada Brook'],
      album,
      durationMs: 180_000,
      hasArt: false,
      sources: [],
    });
    bridge.pages = {
      r1: {
        hit: { id: 'r1', kind: 'artist', title: 'Ada Brook', by: [], detail: null, hasArt: false, openable: true },
        status: 'ready',
        tracks: [row(1, null), row(2, 'Blue Moon'), row(3, null), row(4, 'Blue Moon')],
      },
    };
    const { last } = watch();

    await bridge.playHitPage('r1', 2, 'p3');
    expect(last().current?.track.id).toBe('p3');
    expect([last().history, last().upcoming]).toEqual([2, 1]);

    await bridge.playHitPage('r1', 1, 'p4', undefined, 'Blue Moon');
    expect(last().current?.track.id).toBe('p4');
    expect([last().history, last().upcoming]).toEqual([1, 0]);
  });

  it('jumps to, removes and clears queue entries', async () => {
    bridge = previewBridge();
    const queue = await bridge.getQueue(0, 10);
    const { last } = watch();
    await bridge.removeQueueEntry(queue.items[0].key);
    expect((await bridge.getQueue(0, 1)).items[0].track.id).toBe(queue.items[1].track.id);
    await bridge.jumpToQueueEntry(queue.items[2].key);
    expect(last().current?.track.id).toBe(queue.items[2].track.id);
    await bridge.clearQueue();
    expect(last().upcoming).toBe(0);
  });

  it('changes volume, shuffle and repeat', async () => {
    bridge = previewBridge();
    const { last } = watch();
    await bridge.setVolume(30);
    expect(last().volume).toBe(30);
    await bridge.toggleShuffle();
    expect(last().shuffle).toBe(true);
    await bridge.cycleRepeat();
    expect(last().repeat).toBe('all');
  });

  it('moves the position on while playing, and not while paused', async () => {
    vi.useFakeTimers();
    bridge = previewBridge();
    const { positions } = watch();
    await vi.advanceTimersByTimeAsync(2000);
    expect(positions.length).toBeGreaterThan(0);
    expect(positions[positions.length - 1].positionMs).toBeGreaterThanOrEqual(1500);
    await bridge.togglePlay();
    const seen = positions.length;
    await vi.advanceTimersByTimeAsync(2000);
    expect(positions.length).toBe(seen);
  });

  it('carries the revision of the state it belongs to', async () => {
    vi.useFakeTimers();
    bridge = previewBridge();
    const { positions, last } = watch();
    await bridge.seek(60_000);
    await vi.advanceTimersByTimeAsync(600);
    expect(positions[positions.length - 1].revision).toBe(last().revision);
    expect(positions[positions.length - 1].positionMs).toBeGreaterThanOrEqual(60_000);
  });

  it('supports sleep timer presets and audio settings in preview mode', async () => {
    vi.useFakeTimers();
    bridge = previewBridge();
    const { last } = watch();
    expect(await bridge.getLoudnessNormalization()).toBe(false);
    expect(await bridge.setLoudnessNormalization(true)).toBe(true);
    expect((await bridge.getAudioDevices()).length).toBeGreaterThan(0);

    await bridge.setSleepTimer({ kind: 'duration', minutes: 15 });
    expect((await bridge.getSleepTimer()).kind).toBe('until');
    await vi.advanceTimersByTimeAsync(15 * 60_000);
    expect(last().status).toBe('paused');
    expect((await bridge.getSleepTimer()).kind).toBe('off');
  });

  it('provides synced lyrics, listening stats, and private session in preview mode', async () => {
    bridge = previewBridge();
    const currentId = (await bridge.getPlayerState()).current?.track.id ?? 'track-1';
    const lyrics = await bridge.getLyrics(currentId);
    expect(lyrics.status).toBe('synced');
    expect(lyrics.synced.length).toBeGreaterThan(0);

    const stats = await bridge.getListeningStats('week');
    expect(stats.totalPlays).toBeGreaterThan(0);
    expect(stats.services).toHaveLength(3);
    expect(stats.topTracks.length).toBeGreaterThan(0);

    expect(await bridge.getPrivateSession()).toBe(false);
    expect(await bridge.setPrivateSession(true)).toBe(true);
    expect(await bridge.getPrivateSession()).toBe(true);
  });
});
