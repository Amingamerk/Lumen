import { describe, expect, it } from 'vitest';
import { fakeBridge } from './bridge';

describe('fake window fullscreen', () => {
  it('records the request and tells listeners only about changes', async () => {
    const bridge = fakeBridge();
    const seen: boolean[] = [];
    const off = await bridge.onWindowFullscreenChanged((fullscreen) => seen.push(fullscreen));

    expect(await bridge.isWindowFullscreen()).toBe(false);
    await bridge.setWindowFullscreen(true);
    await bridge.setWindowFullscreen(true);
    expect(await bridge.isWindowFullscreen()).toBe(true);
    await bridge.setWindowFullscreen(false);

    expect(seen).toEqual([true, false]);
    expect(bridge.commands.filter(([name]) => name === 'setWindowFullscreen')).toHaveLength(3);
    off();
    expect(bridge.allListeners).toBe(0);
  });
});
