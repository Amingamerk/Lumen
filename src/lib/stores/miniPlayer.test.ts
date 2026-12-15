import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../testing';
import { MiniPlayerStore } from './miniPlayer.svelte';

describe('mini player store', () => {
  it('starts as Rust says', async () => {
    const bridge = fakeBridge();
    bridge.miniPlayer = true;
    const mini = new MiniPlayerStore(bridge);

    await mini.connect();

    expect(bridge.calls).toContain('getMiniPlayer');
    expect(mini.on).toBe(true);
  });

  it('follows Rust when the tray turns the mini player on and off', async () => {
    const bridge = fakeBridge();
    const mini = new MiniPlayerStore(bridge);
    await mini.connect();

    bridge.emitMiniPlayer(true);
    expect(mini.on).toBe(true);

    bridge.emitMiniPlayer(false);
    expect(mini.on).toBe(false);
  });

  it('asks Rust for the normal window and changes only when Rust says so', async () => {
    const bridge = fakeBridge();
    bridge.miniPlayer = true;
    const mini = new MiniPlayerStore(bridge);
    await mini.connect();

    await mini.leave();

    expect(bridge.commands).toEqual([['setMiniPlayer', false]]);
    expect(mini.on).toBe(false);
  });

  it('stays the mini player and shows why when Rust refuses', async () => {
    const bridge = fakeBridge();
    bridge.miniPlayer = true;
    const mini = new MiniPlayerStore(bridge);
    await mini.connect();
    bridge.failCommands = 'the window failed';

    await mini.leave();

    expect(mini.on).toBe(true);
    expect(mini.error).toBe('the window failed');
  });

  it('asks Rust to move the window from a press on the background', async () => {
    const bridge = fakeBridge();
    const mini = new MiniPlayerStore(bridge);

    await mini.drag();

    expect(bridge.commands).toEqual([['dragMiniPlayer']]);
  });

  it('stops following on disconnect', async () => {
    const bridge = fakeBridge();
    const mini = new MiniPlayerStore(bridge);
    const disconnect = await mini.connect();
    expect(bridge.miniPlayerListeners).toBe(1);

    disconnect();

    expect(bridge.miniPlayerListeners).toBe(0);
  });
});
