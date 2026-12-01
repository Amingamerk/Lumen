import { describe, expect, it, vi } from 'vitest';
import { fakeBridge } from '../testing';
import { SpotifyStore } from './spotify.svelte';

/** A store whose last command Rust refused. */
async function failed() {
  const bridge = fakeBridge();
  const spotify = new SpotifyStore(bridge);
  bridge.failCommands = 'no library';
  await spotify.start();
  expect(spotify.error).toBe('no library');
  return { spotify, bridge };
}

describe('spotify store', () => {
  it('forgets an earlier error once a slice of songs loads', async () => {
    const { spotify } = await failed();

    spotify.songs(1).show(0, 1);

    await vi.waitFor(() => expect(spotify.error).toBeNull());
  });

  it('forgets an earlier error once a slice of the review list loads', async () => {
    const { spotify } = await failed();

    spotify.reviews().show(0, 0);

    await vi.waitFor(() => expect(spotify.error).toBeNull());
  });

  it('says whether Rust took an accepted or kept match', async () => {
    const { spotify, bridge } = await failed();

    expect(await spotify.acceptMatch('s1', 'video000001')).toBe(false);
    expect(await spotify.keepSpotifyMatch('s1')).toBe(false);

    bridge.failCommands = null;

    expect(await spotify.acceptMatch('s1', 'video000001')).toBe(true);
    expect(await spotify.keepSpotifyMatch('s1')).toBe(true);
  });
});
