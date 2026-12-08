import { describe, expect, it, vi } from 'vitest';
import { fakeBridge, youtubeImport } from '../testing';
import { YoutubeImportStore } from './youtubeImport.svelte';

describe('youtube import store', () => {
  it('mirrors Rust and drops an older status', async () => {
    const bridge = fakeBridge();
    bridge.youtubeImported = youtubeImport({ revision: 2, state: 'done', imported: 4 });
    const imports = new YoutubeImportStore(bridge);

    const stop = await imports.connect();
    bridge.emitYoutubeImport(youtubeImport({ revision: 1, state: 'importing' }));
    expect(imports.status?.state).toBe('done');
    bridge.emitYoutubeImport(youtubeImport({ revision: 3, state: 'importing' }));
    expect(imports.status?.state).toBe('importing');

    stop();
    bridge.emitYoutubeImport(youtubeImport({ revision: 4, state: 'idle' }));
    expect(imports.status?.state).toBe('importing');
  });

  it('keeps a failed command error after a slice of songs loads', async () => {
    const bridge = fakeBridge();
    const imports = new YoutubeImportStore(bridge);
    bridge.failCommands = 'no library';
    await imports.start();
    expect(imports.error).toBe('no library');

    const songs = imports.songs(1);
    songs.show(0, 1);

    await vi.waitFor(() => expect(songs.total).toBe(0));
    expect(imports.error).toBe('no library');
  });
});
