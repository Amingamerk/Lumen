import { afterEach, describe, expect, it, vi } from 'vitest';
import type { NowPlaying } from '../ipc';
import { deferred, fakeBridge, playerState } from '../testing';
import { PlayerStore } from './player.svelte';

async function connected(bridge = fakeBridge()) {
  const player = new PlayerStore(bridge);
  const disconnect = await player.connect();
  return { bridge, player, disconnect };
}

afterEach(() => vi.useRealTimers());

describe('player store', () => {
  it('subscribes before the snapshot', async () => {
    const { bridge, player } = await connected();

    expect(bridge.calls).toEqual([
      'onPlayerChanged',
      'onPlayerPosition',
      'onSpotifyAdSkipped',
      'onSleepTimerChanged',
      'getPlayerState',
      'getSleepTimer',
    ]);
    expect(player.state?.status).toBe('idle');
  });

  it('mirrors only what Rust sends', async () => {
    const { bridge, player } = await connected();
    const before = player.state;

    await player.togglePlay();

    expect(player.state).toBe(before);
    bridge.emitPlayer(playerState({ revision: 1, positionMs: 4000 }));
    expect(player.state?.status).toBe('playing');
    expect(player.positionMs).toBe(4000);
  });

  it('starts a radio and gives notice of what Rust says of it', async () => {
    const { bridge, player } = await connected();

    await player.startRadio('t1');
    expect(player.notice).toBeNull();
    bridge.radioNotice = 'From your own history.';
    await player.startRadio('t2');

    expect(bridge.commands).toEqual([
      ['startRadio', 't1'],
      ['startRadio', 't2'],
    ]);
    expect(player.notice).toEqual({ message: 'From your own history.', from: 'command' });
  });

  it('plays a song of a hit page with where it is on the page', async () => {
    const { bridge, player } = await connected();

    await player.playHitPage('a1', 3, 't4');
    await player.playHitPage('a1', 0, 't1', 'soundcloud');
    await player.playHitPage('r1', 1, 't6', undefined, 'Blue Moon');

    expect(bridge.commands).toEqual([
      ['playHitPage', 'a1', 3, 't4'],
      ['playHitPage', 'a1', 0, 't1', 'soundcloud'],
      ['playHitPage', 'r1', 1, 't6', undefined, 'Blue Moon'],
    ]);
  });

  it('sends every command with its arguments', async () => {
    const { bridge, player } = await connected();

    await player.playSearchResult('t1');
    await player.togglePlay();
    await player.next();
    await player.previous();
    await player.seek(5000);
    await player.seekBy(-5000);
    await player.setVolume(35);
    await player.changeVolume(5);
    await player.moveQueueEntry(13, null);
    await player.queueTrack('t2', 'next');
    await player.queueTrack('t3', 'last');
    await player.jumpToQueueEntry(13);
    await player.removeQueueEntry(14);
    await player.clearQueue();
    await player.switchSource('soundcloud');

    expect(bridge.commands).toEqual([
      ['playSearchResult', 't1'],
      ['togglePlay'],
      ['nextTrack'],
      ['previousTrack'],
      ['seek', 5000],
      ['seekBy', -5000],
      ['setVolume', 35],
      ['changeVolume', 5],
      ['moveQueueEntry', 13, null],
      ['queueTrack', 't2', 'next'],
      ['queueTrack', 't3', 'last'],
      ['jumpToQueueEntry', 13],
      ['removeQueueEntry', 14],
      ['clearQueue'],
      ['switchSource', 'soundcloud'],
    ]);
  });

  it('subscribes to everything at once, and reads only when all are on', async () => {
    const bridge = fakeBridge();
    const first = deferred<null>();
    const subscribe = bridge.onPlayerChanged.bind(bridge);
    bridge.onPlayerChanged = (handler) => first.promise.then(() => subscribe(handler));

    const connecting = new PlayerStore(bridge).connect();
    await Promise.resolve();

    expect(bridge.calls).toEqual(['onPlayerPosition', 'onSpotifyAdSkipped', 'onSleepTimerChanged']);
    first.resolve(null);
    (await connecting)();
    expect(bridge.calls).toContain('getPlayerState');
    expect(bridge.playerListeners).toBe(0);
  });

  it('stops the listeners that came late when one could not start', async () => {
    const bridge = fakeBridge();
    const late = deferred<null>();
    const subscribe = bridge.onSleepTimerChanged.bind(bridge);
    bridge.onSleepTimerChanged = (handler) => late.promise.then(() => subscribe(handler));
    bridge.onPlayerChanged = async () => {
      throw 'no events';
    };
    const player = new PlayerStore(bridge);

    const connecting = player.connect();
    await Promise.resolve();
    late.resolve(null);
    (await connecting)();

    expect(player.error).toBe('no events');
    expect(bridge.playerListeners).toBe(0);
  });

  it('keeps what an event said over an older answer to the first read', async () => {
    const bridge = fakeBridge();
    const player = new PlayerStore(bridge);
    bridge.getPlayerState = async () => {
      bridge.emitPlayer(playerState({ revision: 4, positionMs: 100 }));
      bridge.emitPosition({ revision: 4, positionMs: 900 });
      return playerState({ revision: 4, positionMs: 100 });
    };
    bridge.getSleepTimer = async () => {
      bridge.emitSleepTimer({ kind: 'endOfTrack' });
      return { kind: 'off' };
    };

    await player.connect();

    expect(player.positionMs).toBe(900);
    expect(player.sleepTimer).toEqual({ kind: 'endOfTrack' });
  });

  it('drops an older snapshot or event', async () => {
    const bridge = fakeBridge();
    const player = new PlayerStore(bridge);
    bridge.snapshotState = playerState({ revision: 3 });
    bridge.getPlayerState = async () => {
      bridge.emitPlayer(playerState({ revision: 4, volume: 10 }));
      return bridge.snapshotState;
    };

    await player.connect();
    bridge.emitPlayer(playerState({ revision: 3, volume: 20 }));

    expect(player.state?.revision).toBe(4);
    expect(player.state?.volume).toBe(10);
  });

  it('applies a position only for its revision', async () => {
    const { bridge, player } = await connected();
    bridge.emitPlayer(playerState({ revision: 5, positionMs: 1000 }));

    bridge.emitPosition({ revision: 4, positionMs: 9000 });
    bridge.emitPosition({ revision: 6, positionMs: 9000 });
    expect(player.positionMs).toBe(1000);

    bridge.emitPosition({ revision: 5, positionMs: 2000 });
    expect(player.positionMs).toBe(2000);
  });

  it('gives notice of a refused command until one succeeds', async () => {
    const { bridge, player } = await connected();
    bridge.failCommands = 'no queue entry has the key 9';

    await player.moveQueueEntry(9, null);
    expect(player.notice?.message).toBe('no queue entry has the key 9');
    expect(player.error).toBeNull();

    bridge.failCommands = null;
    await player.togglePlay();
    expect(player.notice).toBeNull();
  });

  it('gives a new notice for the same refusal again', async () => {
    const { bridge, player } = await connected();
    bridge.failCommands = 'sample track, cannot be played';
    await player.togglePlay();
    const first = player.notice;
    player.dismissNotice();
    expect(player.notice).toBeNull();

    await player.togglePlay();

    expect(player.notice?.message).toBe('sample track, cannot be played');
    expect(player.notice).not.toBe(first);
  });

  it('gives notice of a playback failure once, which a command leaves up', async () => {
    const { bridge, player } = await connected();
    const failed = { status: 'error' as const, error: 'Lumen could not play “tone”.' };

    bridge.emitPlayer(playerState({ revision: 2, ...failed }));
    const first = player.notice;
    expect(first?.message).toBe(failed.error);
    await player.setVolume(10);
    bridge.emitPlayer(playerState({ revision: 3, volume: 10, ...failed }));
    expect(player.notice).toBe(first);

    bridge.emitPlayer(playerState({ revision: 4 }));
    expect(player.notice).toBeNull();
  });

  it('gives notice again when another track fails', async () => {
    const { bridge, player } = await connected();
    const state = playerState({ revision: 2, status: 'error', error: 'broken' });
    bridge.emitPlayer(state);
    player.dismissNotice();

    const current = { ...(state.current as NowPlaying), key: 2 };
    bridge.emitPlayer({ ...state, revision: 3, current });

    expect(player.notice?.message).toBe('broken');
  });

  it('gives notice once of a song that was skipped, and again for the next one', async () => {
    const { bridge, player } = await connected();
    const skipped = { key: 4, message: 'Lumen skipped “Paper”: this song is unavailable.' };

    bridge.emitPlayer(playerState({ revision: 2, skipped }));
    const first = player.notice;
    expect(first?.message).toBe(skipped.message);
    bridge.emitPlayer(playerState({ revision: 3, skipped, volume: 10 }));
    expect(player.notice).toBe(first);
    player.dismissNotice();
    bridge.emitPlayer(playerState({ revision: 4, skipped }));
    expect(player.notice).toBeNull();

    bridge.emitPlayer(playerState({ revision: 5, skipped: { ...skipped, key: 5 } }));
    expect(player.notice).not.toBeNull();
  });

  it('gives notice again of a song once the last notice of it was over', async () => {
    const { bridge, player } = await connected();
    const skipped = { key: 4, message: 'Spotify’s player stopped on “Paper”.' };
    bridge.emitPlayer(playerState({ revision: 2, skipped }));
    player.dismissNotice();
    // The song opens, and later fails again.
    bridge.emitPlayer(playerState({ revision: 3, skipped: null }));

    bridge.emitPlayer(playerState({ revision: 4, skipped }));

    expect(player.notice?.message).toBe(skipped.message);
  });

  it('gives a new notice of the same song when what happened to it changes', async () => {
    const { bridge, player } = await connected();
    const fellBack = { key: 4, message: 'Spotify’s player stopped on “Paper”, so Lumen looks for its match.' };
    bridge.emitPlayer(playerState({ revision: 2, skipped: fellBack }));

    const skipped = { key: 4, message: 'Lumen skipped “Paper”: no match was found.' };
    bridge.emitPlayer(playerState({ revision: 3, skipped }));

    expect(player.notice?.message).toBe(skipped.message);
  });

  it('says a failure again when Play is pressed and it fails again', async () => {
    const { bridge, player } = await connected();
    const failed = playerState({ revision: 2, status: 'error', error: 'missing' });
    bridge.emitPlayer(failed);
    player.dismissNotice();

    await player.togglePlay();
    bridge.emitPlayer({ ...failed, revision: 3 });

    expect(player.notice?.message).toBe('missing');
  });

  it('keeps why it could not connect', async () => {
    const bridge = fakeBridge();
    bridge.getPlayerState = async () => {
      throw 'ipc unavailable';
    };

    const { player } = await connected(bridge);

    expect(player.error).toBe('ipc unavailable');
  });

  it('stops listening', async () => {
    const { bridge, disconnect } = await connected();
    expect(bridge.playerListeners).toBe(4);

    disconnect();

    expect(bridge.playerListeners).toBe(0);
  });

  it('mirrors sleep timer changes from Rust without polling', async () => {
    vi.useFakeTimers();
    const { bridge, player } = await connected();
    expect(player.sleepTimer).toEqual({ kind: 'off' });

    await player.setSleepTimer({ kind: 'endOfTrack' });
    expect(player.sleepTimer).toEqual({ kind: 'endOfTrack' });

    bridge.emitSleepTimer({ kind: 'off' });
    expect(player.sleepTimer).toEqual({ kind: 'off' });

    await vi.advanceTimersByTimeAsync(60_000);
    expect(bridge.calls.filter((call) => call === 'getSleepTimer')).toHaveLength(1);
  });

  it('says for a few seconds that a Spotify ad was skipped, from the latest one', async () => {
    vi.useFakeTimers();
    const { bridge, player } = await connected();
    expect(player.adSkipped).toBe(false);

    bridge.emitSpotifyAdSkipped();
    expect(player.adSkipped).toBe(true);
    vi.advanceTimersByTime(4000);
    bridge.emitSpotifyAdSkipped();
    vi.advanceTimersByTime(4000);
    expect(player.adSkipped).toBe(true);
    vi.advanceTimersByTime(2000);

    expect(player.adSkipped).toBe(false);
  });

  it('leaves no notice or timer behind once it stops listening', async () => {
    vi.useFakeTimers();
    const { bridge, player, disconnect } = await connected();
    bridge.emitSpotifyAdSkipped();

    disconnect();

    expect(player.adSkipped).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('clears a short confirmation after four seconds', () => {
    vi.useFakeTimers();
    const player = new PlayerStore(fakeBridge());

    player.say('Added Song to the queue');
    expect(player.notice?.message).toBe('Added Song to the queue');
    vi.advanceTimersByTime(3999);
    expect(player.notice).not.toBeNull();
    vi.advanceTimersByTime(1);

    expect(player.notice).toBeNull();
  });

  it('does not let a confirmation replace a playback failure notice', async () => {
    vi.useFakeTimers();
    const { bridge, player } = await connected();
    bridge.emitPlayer(playerState({ revision: 2, status: 'error', error: 'Song could not play' }));
    const before = player.notice;
    expect(before?.from).toBe('playback');

    player.say('Added Song to the queue');
    vi.advanceTimersByTime(5000);

    expect(player.notice).toBe(before);
  });

  it('never polls', async () => {
    vi.useFakeTimers();
    const { bridge } = await connected();

    await vi.advanceTimersByTimeAsync(60_000);

    expect(bridge.calls.filter((call) => call === 'getPlayerState')).toHaveLength(1);
  });
});
