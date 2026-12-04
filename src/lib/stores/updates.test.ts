import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../testing';
import { UpdatesStore } from './updates.svelte';

describe('updates store', () => {
  it('shows whether yt-dlp is kept current, as Rust answers', async () => {
    const bridge = fakeBridge();
    bridge.ytdlpAutoUpdate = false;
    const updates = new UpdatesStore(bridge);

    await updates.connect();

    expect(bridge.calls).toContain('getYtdlpAutoUpdate');
    expect(updates.ytdlpAutoUpdate).toBe(false);
  });

  it('sends the switch to Rust and shows what Rust kept', async () => {
    const bridge = fakeBridge();
    const updates = new UpdatesStore(bridge);
    await updates.connect();

    await updates.setYtdlpAutoUpdate(false);

    expect(bridge.commands).toEqual([['setYtdlpAutoUpdate', false]]);
    expect(updates.ytdlpAutoUpdate).toBe(false);
  });

  it('keeps the switch as it was when Rust refuses the change', async () => {
    const bridge = fakeBridge();
    const updates = new UpdatesStore(bridge);
    await updates.connect();
    bridge.failCommands = 'the library is not open';

    await updates.setYtdlpAutoUpdate(false);

    expect(updates.ytdlpAutoUpdate).toBe(true);
    expect(updates.error).toBe('the library is not open');
  });

  it('keeps a change made while the first answer was on its way', async () => {
    const bridge = fakeBridge();
    const updates = new UpdatesStore(bridge);
    const connecting = updates.connect();

    await updates.setYtdlpAutoUpdate(false);
    await connecting;

    expect(updates.ytdlpAutoUpdate).toBe(false);
  });
});
