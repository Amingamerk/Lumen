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
  it('keeps a failed command error after a slice of songs loads', async () => {
    const { spotify } = await failed();

    const songs = spotify.songs(1);
    songs.show(0, 1);

    await vi.waitFor(() => expect(songs.total).toBe(0));
    expect(spotify.error).toBe('no library');
  });

  it('keeps a failed command error after a slice of the review list loads', async () => {
    const { spotify } = await failed();

    const reviews = spotify.reviews();
    reviews.show(0, 0);

    await vi.waitFor(() => expect(reviews.total).not.toBeNull());
    expect(spotify.error).toBe('no library');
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
