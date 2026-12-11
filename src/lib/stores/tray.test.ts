import { describe, expect, it } from 'vitest';
import { fakeBridge } from '../testing';
import { TrayStore } from './tray.svelte';

describe('tray store', () => {
  it('shows whether closing the window keeps Lumen in the tray, as Rust answers', async () => {
    const bridge = fakeBridge();
    bridge.closeToTray = false;
    const tray = new TrayStore(bridge);

    await tray.connect();

    expect(bridge.calls).toContain('getCloseToTray');
    expect(tray.closeToTray).toBe(false);
  });

  it('sends the switch to Rust and shows what Rust kept', async () => {
    const bridge = fakeBridge();
    const tray = new TrayStore(bridge);
    await tray.connect();

    await tray.setCloseToTray(false);

    expect(bridge.commands).toEqual([['setCloseToTray', false]]);
    expect(tray.closeToTray).toBe(false);
  });

  it('keeps the switch as it was when Rust refuses the change', async () => {
    const bridge = fakeBridge();
    const tray = new TrayStore(bridge);
    await tray.connect();
    bridge.failCommands = 'the library is not open';

    await tray.setCloseToTray(false);

    expect(tray.closeToTray).toBe(true);
    expect(tray.error).toBe('the library is not open');
  });

  it('keeps a change made while the first answer was on its way', async () => {
    const bridge = fakeBridge();
    const tray = new TrayStore(bridge);
    const connecting = tray.connect();

    await tray.setCloseToTray(false);
    await connecting;

    expect(tray.closeToTray).toBe(false);
  });
});
