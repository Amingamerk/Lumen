import { describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { SoundcloudImportStore } from './soundcloudImport.svelte';

describe('soundcloud import store', () => {
  it('forgets an earlier error once a slice of songs loads', async () => {
    const bridge = fakeBridge();
    const imports = new SoundcloudImportStore(bridge);
    bridge.failCommands = 'no library';
    await imports.start();
    expect(imports.error).toBe('no library');

    imports.songs(1).show(0, 1);

    await vi.waitFor(() => expect(imports.error).toBeNull());
  });
});
