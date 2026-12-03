import { describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { SoundcloudImportStore } from './soundcloudImport.svelte';

describe('soundcloud import store', () => {
  it('keeps a failed command error after a slice of songs loads', async () => {
    const bridge = fakeBridge();
    const imports = new SoundcloudImportStore(bridge);
    bridge.failCommands = 'no library';
    await imports.start();
    expect(imports.error).toBe('no library');

    const songs = imports.songs(1);
    songs.show(0, 1);

    await vi.waitFor(() => expect(songs.total).toBe(0));
    expect(imports.error).toBe('no library');
  });
});
