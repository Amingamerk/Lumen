import { describe, expect, it, vi } from 'vitest';
import { UpdateReport } from '../libraryUpdate';
import { fakeBridge } from '../testing';
import { connectAppStores, createAppStores } from './registry.svelte';

const settled = () => new Promise((resolve) => setTimeout(resolve));

function start(bridge = fakeBridge()) {
  const stores = createAppStores(bridge);
  const stop = connectAppStores(stores, new UpdateReport(() => {}));
  return { bridge, stores, stop };
}

describe('connectAppStores and Home', () => {
  it('asks for Home once the catalog listens', async () => {
    const { bridge, stop } = start();

    await vi.waitFor(() => expect(bridge.calls).toContain('getHome'));
    stop();
  });

  it('leaves Home to its page, and the failure to be seen, when the catalog cannot listen', async () => {
    const bridge = fakeBridge();
    bridge.onLikesChanged = async () => {
      throw 'no events';
    };

    const { stores, stop } = start(bridge);
    await settled();

    expect(bridge.calls).not.toContain('getHome');
    expect(stores.catalog.error).toBe('no events');
    const leave = stores.catalog.watchHome();
    await vi.waitFor(() => expect(stores.catalog.home).not.toBeNull());
    leave();
    stop();
  });

  it('asks for nothing when it is disconnected before the catalog listens', async () => {
    const { bridge, stop } = start();

    stop();
    await settled();

    expect(bridge.calls).not.toContain('getHome');
  });
});
